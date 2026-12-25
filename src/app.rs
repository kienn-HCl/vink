//! winit のイベントループと描画の結線。
//!
//! ここはウィンドウシステムの面倒を見るだけで、編集の意味論は持たない。
//! キーは [`crate::input`] に、状態は [`crate::editor`] に、描画は [`crate::render`] に渡す。
//!
//! 絵は CPU で [`Frame`] に描き、softbuffer でウィンドウへそのまま転送する。GPU も
//! サーフェスの構成も持たないので、GPU の無いマシンでも同じ経路で動く (§9 の描画バックエンド)。

use std::num::NonZeroU32;
use std::sync::Arc;

use kurbo::Size;
use softbuffer::{Context, Surface};
use vello_cpu::Pixmap;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{Ime, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId};

use crate::editor::Editor;
use crate::ime;
use crate::input::from_winit;
use crate::pointer::{Pointer, PointerEvent};
use crate::render::{self, Frame, Painter};

/// ウィンドウの初期サイズ (論理px)。既定のキャンバス 800x600 とステータスラインが収まる大きさ。
const INITIAL_WINDOW: LogicalSize<u32> = LogicalSize::new(900, 700);

/// 描画先の一辺の上限 (物理px)。vello_cpu の描画先は u16 で大きさを持つ。
const MAX_SIDE: u32 = u16::MAX as u32;

type WindowSurface = Surface<Arc<Window>, Arc<Window>>;

enum RenderState {
    Active {
        surface: WindowSurface,
        window: Arc<Window>,
    },
    /// 中断中。再開時に使い回せるようウィンドウだけ保持する。
    Suspended(Option<Arc<Window>>),
}

pub struct App {
    state: RenderState,
    frame: Frame,
    painter: Painter,
    editor: Editor,
    modifiers: ModifiersState,
    /// マウスの状態機械 (§6)。パンとズームだけをエディタへ渡す。
    pointer: Pointer,
    /// IME を開いているか (M13)。エディタが文字列を受けるモードのときだけ開く。
    ime_allowed: bool,
}

impl App {
    pub fn new(painter: Painter) -> Self {
        let mut editor = Editor::default();
        // 設定ファイル (M10)。失敗しても起動は止めず、ステータスラインに出す。
        editor.load_startup_config();
        Self {
            state: RenderState::Suspended(None),
            // 大きさは最初の描画で合わせる。
            frame: Frame::new(1, 1),
            painter,
            editor,
            modifiers: ModifiersState::empty(),
            pointer: Pointer::new(),
            ime_allowed: false,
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
            // 合成された複数の文字は、文字列を受けるモードでだけ文字として入れる。
            if let Some(text) = from_winit::multi_char_text(event, self.modifiers)
                && self.editor.accepts_text()
            {
                self.editor.feed_text(text);
                return true;
            }
            return false;
        };
        self.editor.feed_key(key);
        true
    }

    /// IME の開け閉めをエディタのモードに合わせる (M13)。
    ///
    /// コマンドラインでだけ開き、変換の候補窓はステータスラインの位置に出してもらう。
    /// ノーマルモードで開いたままだと `hjkl` が IME に取られる。抜けるときは日本語入力をオフにする。
    fn sync_ime(&mut self, window: &Window) {
        let allowed = self.editor.accepts_text();
        if allowed != self.ime_allowed {
            // 抜けるときは日本語入力をオフにしてから閉じる。次に入ったとき英数から始まるように。
            if !allowed {
                ime::turn_off(window);
            }
            window.set_ime_allowed(allowed);
            self.ime_allowed = allowed;
        }
        // 文字を打っているあいだは、候補窓を打つ位置のすぐ下に出す。
        if let Some(caret) = self.editor.typing_caret() {
            let at = self.editor.view.to_screen(caret);
            // 既にある文字に打っているなら、その文字の大きさで測る。
            let size = self
                .editor
                .typing_preview()
                .map_or(self.editor.text_size, |preview| preview.text.size);
            let line = size * self.editor.view.scale();
            window.set_ime_cursor_area(
                PhysicalPosition::new(at.x, at.y - line),
                PhysicalSize::new(1.0, line * 1.3),
            );
        } else if allowed {
            let size = window.inner_size();
            let height = render::status_height(window.scale_factor());
            window.set_ime_cursor_area(
                PhysicalPosition::new(0.0, f64::from(size.height) - height),
                PhysicalSize::new(f64::from(size.width), height),
            );
        }
    }

    /// マウスから来たビュー操作をエディタへ渡す。ビューが変わったときだけ再描画する。
    ///
    /// テキストモードでは変換候補の窓がカーソルの画面位置に依るので、置き直す。
    fn apply_pointer(&mut self, event: PointerEvent, window: &Window) {
        let changed = match event {
            PointerEvent::Pan(delta) => self.editor.pan_by(delta),
            PointerEvent::Zoom { steps, focus } => self.editor.zoom_at(steps, focus),
        };
        if !changed {
            return;
        }
        if self.editor.accepts_text() {
            self.sync_ime(window);
        }
        window.request_redraw();
    }

    fn render(&mut self) {
        let RenderState::Active { surface, window } = &mut self.state else {
            return;
        };

        let size = window.inner_size();
        let width = size.width.min(MAX_SIDE);
        let height = size.height.min(MAX_SIDE);
        // 最小化などで面積が 0 の間は描かない。
        let (Some(nz_width), Some(nz_height)) = (NonZeroU32::new(width), NonZeroU32::new(height))
        else {
            return;
        };
        if let Err(error) = surface.resize(nz_width, nz_height) {
            eprintln!("描画先の大きさを合わせられない: {error}");
            return;
        }

        let window_size = Size::new(f64::from(width), f64::from(height));
        let scale = window.scale_factor();
        // 表示領域が変われば可視範囲も変わる。ウィンドウの大きさを知っているのはここだけ
        // なので、描く前に毎回伝える。
        self.editor
            .set_view_area(render::canvas_area(window_size, scale), scale);

        // MAX_SIDE で抑えてあるので u16 に収まる。
        self.frame.begin(width as u16, height as u16);
        self.painter
            .draw(&mut self.frame, &self.editor, window_size, scale);
        let pixmap = self.frame.render();

        // 失敗しても次の打鍵で描き直せばよい。落とすほどのことではない。
        let mut buffer = match surface.buffer_mut() {
            Ok(buffer) => buffer,
            Err(error) => {
                eprintln!("描画先を取得できない: {error}");
                return;
            }
        };
        copy_to_buffer(pixmap, &mut buffer);
        if let Err(error) = buffer.present() {
            eprintln!("表示に失敗: {error}");
        }
    }
}

/// 乗算済み RGBA を softbuffer の形式 (`0x00RRGGBB`) に詰め替える。
///
/// 背景を不透明で塗っているので、乗算済みでもそのままの値が色になる。
fn copy_to_buffer(pixmap: &Pixmap, buffer: &mut [u32]) {
    for (out, pixel) in buffer.iter_mut().zip(pixmap.data()) {
        *out = u32::from(pixel.r) << 16 | u32::from(pixel.g) << 8 | u32::from(pixel.b);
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

        let context = Context::new(window.clone()).expect("描画先の初期化に失敗");
        let surface = Surface::new(&context, window.clone()).expect("描画先の生成に失敗");
        window.request_redraw();
        self.state = RenderState::Active { surface, window };
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if let RenderState::Active { window, .. } = &self.state {
            self.state = RenderState::Suspended(Some(window.clone()));
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let RenderState::Active { window, .. } = &self.state else {
            return;
        };
        if window.id() != id {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                if self.editor.request_close() {
                    event_loop.exit();
                } else {
                    window.request_redraw();
                }
            }
            WindowEvent::Resized(_) => window.request_redraw(),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(delta) = self.pointer.cursor_moved(position) {
                    let window = window.clone();
                    self.apply_pointer(PointerEvent::Pan(delta), &window);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.pointer.mouse_button(button, state);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let window = window.clone();
                let dpi = window.scale_factor();
                if let Some(event) = self.pointer.wheel(delta, dpi, self.modifiers) {
                    self.apply_pointer(event, &window);
                }
            }
            WindowEvent::Focused(false) => self.pointer.focus_lost(),
            WindowEvent::KeyboardInput { event, .. } => {
                let window = window.clone();
                if self.handle_key(&event) {
                    if self.editor.should_quit() {
                        event_loop.exit();
                        return;
                    }
                    self.sync_ime(&window);
                    window.request_redraw();
                }
            }
            // IME (M13)。確定した文字列はコマンドラインへ入り、変換中の文字列は表示だけする。
            WindowEvent::Ime(ime) => {
                let window = window.clone();
                match ime {
                    Ime::Commit(text) => self.editor.feed_text(&text),
                    Ime::Preedit(text, _) => self.editor.set_preedit(&text),
                    Ime::Enabled | Ime::Disabled => self.editor.set_preedit(""),
                }
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello_cpu::color::PremulRgba8;

    #[test]
    fn ピクセルを_0rgb_に詰め替える() {
        let mut pixmap = Pixmap::new(2, 1);
        pixmap.set_pixel(
            1,
            0,
            PremulRgba8 {
                r: 0x12,
                g: 0x34,
                b: 0x56,
                a: 0xff,
            },
        );
        let mut buffer = [0xdead_beef; 2];
        copy_to_buffer(&pixmap, &mut buffer);
        assert_eq!(buffer, [0x0000_0000, 0x0012_3456]);
    }
}
