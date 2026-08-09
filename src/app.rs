//! winit のイベントループと vello レンダラの結線。
//!
//! ここはウィンドウシステムと GPU の面倒を見るだけで、編集の意味論は持たない。
//! キーは [`crate::input`] に、状態は [`crate::editor`] に、描画は [`crate::render`] に渡す。

use std::sync::Arc;

use vello::kurbo::Size;
use vello::peniko::color::palette;
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu::{self, CurrentSurfaceTexture};
use vello::{AaConfig, Renderer, RendererOptions, Scene};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId};

use crate::editor::Editor;
use crate::input::from_winit;
use crate::render::{self, Painter};

/// ウィンドウの初期サイズ (論理px)。既定のキャンバス 800x600 とステータスラインが収まる大きさ。
const INITIAL_WINDOW: LogicalSize<u32> = LogicalSize::new(900, 700);

enum RenderState {
    Active {
        surface: Box<RenderSurface<'static>>,
        /// 最小化などで面積が 0 になっている間は描画を止める。
        drawable: bool,
        window: Arc<Window>,
    },
    /// 中断中。再開時に使い回せるようウィンドウだけ保持する。
    Suspended(Option<Arc<Window>>),
}

pub struct App {
    context: RenderContext,
    /// wgpu デバイスごとのレンダラ。
    renderers: Vec<Option<Renderer>>,
    state: RenderState,
    scene: Scene,
    painter: Painter,
    editor: Editor,
    modifiers: ModifiersState,
}

impl App {
    pub fn new(painter: Painter) -> Self {
        Self {
            context: RenderContext::new(),
            renderers: Vec::new(),
            state: RenderState::Suspended(None),
            scene: Scene::new(),
            painter,
            editor: Editor::default(),
            modifiers: ModifiersState::empty(),
        }
    }

    pub fn run(mut self) -> Result<(), winit::error::EventLoopError> {
        let event_loop = EventLoop::new()?;
        event_loop.run_app(&mut self)
    }

    /// 1打鍵を処理する。再描画が必要なら true。
    ///
    /// 未確定・破棄・未割り当てのいずれでもステータスラインの表示は変わるので、
    /// キーを解釈できた時点で再描画する。
    fn handle_key(&mut self, event: &winit::event::KeyEvent) -> bool {
        let Some(key) = from_winit::translate(event, self.modifiers) else {
            return false;
        };
        self.editor.feed_key(key);
        true
    }

    fn render(&mut self) {
        let RenderState::Active {
            surface,
            drawable: true,
            window,
        } = &mut self.state
        else {
            return;
        };

        let width = surface.config.width;
        let height = surface.config.height;
        let window_size = Size::new(f64::from(width), f64::from(height));
        let scale = window.scale_factor();
        // 表示領域が変われば可視範囲も変わる。ウィンドウの大きさを知っているのはここだけ
        // なので、描く前に毎回伝える。
        self.editor
            .set_view_area(render::canvas_area(window_size, scale), scale);

        self.scene.reset();
        self.painter
            .draw(&mut self.scene, &self.editor, window_size, scale);

        let device_handle = &self.context.devices[surface.dev_id];
        // vello はサーフェスに直接描けないので、テクスチャに描いてから blit する。
        self.renderers[surface.dev_id]
            .as_mut()
            .expect("レンダラが未初期化")
            .render_to_texture(
                &device_handle.device,
                &device_handle.queue,
                &self.scene,
                &surface.target_view,
                &vello::RenderParams {
                    base_color: palette::css::BLACK,
                    width,
                    height,
                    antialiasing_method: AaConfig::Msaa16,
                },
            )
            .expect("テクスチャへの描画に失敗");

        // `Suboptimal` は「表示はできるが構成が合っていない」で、テクスチャを伴う。
        // ここで先にサーフェスを組み直すと、そのテクスチャを掴んだままサーフェスを
        // 作り直すことになり wgpu の検証に落ちる。描いて present してから組み直す。
        let (surface_texture, reconfigure) = match surface.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(texture) => (texture, false),
            CurrentSurfaceTexture::Suboptimal(texture) => (texture, true),
            CurrentSurfaceTexture::Outdated => {
                self.context.configure_surface(surface);
                window.request_redraw();
                return;
            }
            CurrentSurfaceTexture::Occluded | CurrentSurfaceTexture::Timeout => {
                window.request_redraw();
                return;
            }
            CurrentSurfaceTexture::Lost => panic!("サーフェスが失われた"),
            CurrentSurfaceTexture::Validation => panic!("サーフェス取得で検証エラー"),
        };

        let mut encoder =
            device_handle
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Surface Blit"),
                });
        surface.blitter.copy(
            &device_handle.device,
            &mut encoder,
            &surface.target_view,
            &surface_texture
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
        );
        device_handle.queue.submit([encoder.finish()]);
        surface_texture.present();
        // テクスチャを手放したので、ここなら安全に組み直せる。
        if reconfigure {
            self.context.configure_surface(surface);
            window.request_redraw();
        }
        let device_handle = &self.context.devices[surface.dev_id];
        device_handle
            .device
            .poll(wgpu::PollType::Poll)
            .expect("デバイスのポーリングに失敗");
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let RenderState::Suspended(cached) = &mut self.state else {
            return;
        };
        let window = cached.take().unwrap_or_else(|| {
            let attributes = Window::default_attributes()
                .with_inner_size(INITIAL_WINDOW)
                .with_resizable(true)
                .with_title("vink");
            Arc::new(
                event_loop
                    .create_window(attributes)
                    .expect("ウィンドウの生成に失敗"),
            )
        });

        let size = window.inner_size();
        let surface = pollster::block_on(self.context.create_surface(
            window.clone(),
            size.width,
            size.height,
            wgpu::PresentMode::AutoVsync,
        ))
        .expect("サーフェスの生成に失敗");

        self.renderers
            .resize_with(self.context.devices.len(), || None);
        self.renderers[surface.dev_id].get_or_insert_with(|| {
            Renderer::new(
                &self.context.devices[surface.dev_id].device,
                RendererOptions::default(),
            )
            .expect("レンダラの生成に失敗")
        });

        self.state = RenderState::Active {
            surface: Box::new(surface),
            drawable: size.width != 0 && size.height != 0,
            window,
        };
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if let RenderState::Active { window, .. } = &self.state {
            self.state = RenderState::Suspended(Some(window.clone()));
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let RenderState::Active {
            surface,
            drawable,
            window,
        } = &mut self.state
        else {
            return;
        };
        if window.id() != id {
            return;
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                *drawable = size.width != 0 && size.height != 0;
                if *drawable {
                    self.context
                        .resize_surface(surface, size.width, size.height);
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                let window = window.clone();
                if self.handle_key(&event) {
                    if self.editor.should_quit() {
                        event_loop.exit();
                        return;
                    }
                    window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }
}
