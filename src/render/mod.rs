//! 画面表示 (仕様書 §6)。
//!
//! エディタの状態から vello の [`Scene`] を組み立てる。M1 の描画対象は
//! グリッド付きキャンバス・カーソル・ステータスラインの3つ。

pub mod text;

use skrifa::raw::ReadError;
use vello::Scene;
use vello::kurbo::{Affine, Line, Point, Rect, Size, Stroke};
use vello::peniko::{Color, Fill};

use crate::editor::Editor;
use text::Font;

/// 埋め込みフォント。詳細と選定理由は [`text`] を参照。
pub const FONT_BYTES: &[u8] = include_bytes!("../../assets/DejaVuSansMono.ttf");

/// ステータスラインの高さ (論理px)。
const STATUS_HEIGHT: f64 = 22.0;
/// ステータスラインの文字サイズ (論理px)。
const STATUS_FONT_SIZE: f64 = 13.0;
/// ステータスラインの左右余白 (論理px)。
const STATUS_PADDING: f64 = 8.0;
/// カーソル十字の腕の長さ (論理px)。
const CURSOR_ARM: f64 = 9.0;
/// 何グリッドおきに強調線を入れるか。
const GRID_MAJOR_EVERY: u32 = 8;
/// グリッド線の間隔がこれ未満 (画面px) になったら細線を省く。
const GRID_MIN_SPACING: f64 = 3.0;

pub struct Theme {
    /// キャンバスの外側。
    pub background: Color,
    /// キャンバス面。
    pub paper: Color,
    pub grid_minor: Color,
    pub grid_major: Color,
    pub cursor: Color,
    pub status_background: Color,
    pub status_foreground: Color,
    pub status_mode: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: Color::from_rgb8(0x24, 0x24, 0x28),
            paper: Color::from_rgb8(0xff, 0xff, 0xff),
            grid_minor: Color::from_rgb8(0xe4, 0xe4, 0xea),
            grid_major: Color::from_rgb8(0xc4, 0xc4, 0xd0),
            cursor: Color::from_rgb8(0xe0, 0x48, 0x3c),
            status_background: Color::from_rgb8(0x2e, 0x2e, 0x34),
            status_foreground: Color::from_rgb8(0xc8, 0xc8, 0xd0),
            status_mode: Color::from_rgb8(0x7f, 0xc8, 0x6a),
        }
    }
}

/// キャンバス座標と画面座標の対応。
///
/// M1 はズーム・パンを持たないので、DPI 倍率のぶんだけ拡大してウィンドウ中央に置く。
/// `zz` `zi` `zo` (§4.1) を実装するときは、ここに zoom と offset を持たせる。
#[derive(Debug, Clone, Copy)]
struct Viewport {
    /// キャンバス原点の画面位置。
    origin: Point,
    zoom: f64,
}

impl Viewport {
    fn to_screen(self, p: Point) -> Point {
        Point::new(
            self.origin.x + p.x * self.zoom,
            self.origin.y + p.y * self.zoom,
        )
    }
}

pub struct Painter {
    font: Font,
    theme: Theme,
}

impl Painter {
    pub fn new() -> Result<Self, ReadError> {
        Ok(Self {
            font: Font::from_bytes(FONT_BYTES)?,
            theme: Theme::default(),
        })
    }

    /// エディタの現在状態を `scene` に描く。
    ///
    /// `window` はウィンドウの物理サイズ、`scale` は DPI 倍率。
    pub fn draw(&self, scene: &mut Scene, editor: &Editor, window: Size, scale: f64) {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            self.theme.background,
            None,
            &window.to_rect(),
        );

        let status_height = (STATUS_HEIGHT * scale).round();
        let canvas_area = Size::new(window.width, (window.height - status_height).max(0.0));
        // 原点を整数に丸めておくと、グリッド線が半端な位置に来てぼやけない。
        let viewport = Viewport {
            origin: Point::new(
                ((canvas_area.width - editor.canvas.width * scale) / 2.0).round(),
                ((canvas_area.height - editor.canvas.height * scale) / 2.0).round(),
            ),
            zoom: scale,
        };

        self.draw_canvas(scene, editor, viewport);
        self.draw_cursor(scene, editor, viewport, scale);
        self.draw_status_line(scene, editor, window, status_height, scale);
    }

    /// キャンバス面とグリッド (§3.3, §6)。
    fn draw_canvas(&self, scene: &mut Scene, editor: &Editor, viewport: Viewport) {
        let top_left = viewport.to_screen(Point::ZERO);
        let bottom_right =
            viewport.to_screen(editor.canvas.to_rect().origin() + editor.canvas.to_vec2());
        let paper = Rect::from_points(top_left, bottom_right);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            self.theme.paper,
            None,
            &paper,
        );

        let spacing = editor.grid * viewport.zoom;
        if spacing <= 0.0 {
            return;
        }
        let stroke = Stroke::new(1.0);
        // 1px の線は座標を半ピクセルずらすと縁がにじまない。
        let crisp = |v: f64| v.round() + 0.5;

        let mut draw_lines = |count: u32, vertical: bool| {
            for i in 0..=count {
                let major = i % GRID_MAJOR_EVERY == 0;
                if !major && spacing < GRID_MIN_SPACING {
                    continue;
                }
                let color = if major {
                    self.theme.grid_major
                } else {
                    self.theme.grid_minor
                };
                let offset = f64::from(i) * spacing;
                let line = if vertical {
                    let x = crisp(top_left.x + offset);
                    Line::new((x, paper.y0), (x, paper.y1))
                } else {
                    let y = crisp(top_left.y + offset);
                    Line::new((paper.x0, y), (paper.x1, y))
                };
                scene.stroke(&stroke, Affine::IDENTITY, color, None, &line);
            }
        };

        draw_lines((editor.canvas.width / editor.grid).floor() as u32, true);
        draw_lines((editor.canvas.height / editor.grid).floor() as u32, false);
    }

    /// カーソルの十字マーカー (§6)。
    fn draw_cursor(&self, scene: &mut Scene, editor: &Editor, viewport: Viewport, scale: f64) {
        let center = viewport.to_screen(editor.cursor());
        let arm = CURSOR_ARM * scale;
        let stroke = Stroke::new(2.0 * scale);
        for line in [
            Line::new((center.x - arm, center.y), (center.x + arm, center.y)),
            Line::new((center.x, center.y - arm), (center.x, center.y + arm)),
        ] {
            scene.stroke(&stroke, Affine::IDENTITY, self.theme.cursor, None, &line);
        }
    }

    /// 最下部のステータスライン (§6)。
    ///
    /// M1 で出すのはモード・カーソル座標・入力中のキーシーケンス。
    /// 選択数とマクロ録画表示は対応する機能ができたときに足す (M4/M5)。
    fn draw_status_line(
        &self,
        scene: &mut Scene,
        editor: &Editor,
        window: Size,
        height: f64,
        scale: f64,
    ) {
        let top = window.height - height;
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            self.theme.status_background,
            None,
            &Rect::new(0.0, top, window.width, window.height),
        );

        let size = STATUS_FONT_SIZE * scale;
        let baseline = self.font.centered_baseline(top, height, size);
        let mut x = STATUS_PADDING * scale;

        let mode = editor.mode.label();
        self.font.draw(
            scene,
            mode,
            Point::new(x, baseline),
            size,
            self.theme.status_mode,
        );
        x += self.font.width(mode, size);

        let cursor = editor.cursor();
        let rest = format!(
            " | ({}, {}) | {}",
            cursor.x.round() as i64,
            cursor.y.round() as i64,
            editor.parser.pending_display(),
        );
        self.font.draw(
            scene,
            &rest,
            Point::new(x, baseline),
            size,
            self.theme.status_foreground,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ビューポートはキャンバス座標を画面座標に写す() {
        let viewport = Viewport {
            origin: Point::new(50.0, 20.0),
            zoom: 2.0,
        };
        assert_eq!(viewport.to_screen(Point::ZERO), Point::new(50.0, 20.0));
        assert_eq!(
            viewport.to_screen(Point::new(8.0, 8.0)),
            Point::new(66.0, 36.0)
        );
    }

    #[test]
    fn 描画がパニックせずシーンを埋める() {
        let painter = Painter::new().expect("フォント読み込み");
        let editor = Editor::default();
        let mut scene = Scene::new();
        painter.draw(&mut scene, &editor, Size::new(900.0, 700.0), 1.0);
        assert!(scene.encoding().n_paths > 0, "パスが1つも積まれていない");
    }

    #[test]
    fn 極端に小さいウィンドウでも描画できる() {
        let painter = Painter::new().expect("フォント読み込み");
        let editor = Editor::default();
        let mut scene = Scene::new();
        painter.draw(&mut scene, &editor, Size::new(1.0, 1.0), 1.0);
    }
}
