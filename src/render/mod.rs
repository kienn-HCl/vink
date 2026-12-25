//! 画面表示 (仕様書 §6)。
//!
//! エディタの状態を [`Frame`] に描く。描画対象は
//! グリッド付きキャンバス、オブジェクト、カーソル、相対目盛り、ヒントラベル、
//! ステータスライン。

mod canvas;
mod frame;
mod overlay;
mod popup;
mod status;
pub mod text;
mod theme;

use kurbo::{Affine, Size, Stroke};
use skrifa::raw::ReadError;

use crate::document::Style;
use crate::editor::Editor;
use crate::mode::Mode;
pub use frame::Frame;
use text::Font;
use theme::Theme;

/// 埋め込みフォント。詳細と選定理由は [`text`] を参照。
pub const FONT_BYTES: &[u8] = include_bytes!("../../assets/DejaVuSansMono.ttf");

/// ステータスラインの高さ (論理px)。
const STATUS_HEIGHT: f64 = 22.0;
/// ステータスラインの文字サイズ (論理px)。
const STATUS_FONT_SIZE: f64 = 13.0;
/// ステータスラインの左右余白 (論理px)。
const STATUS_PADDING: f64 = 8.0;

/// ステータスラインの高さ (物理px)。IME の候補窓をその位置に出すのに使う (M13)。
pub fn status_height(scale: f64) -> f64 {
    (STATUS_HEIGHT * scale).round()
}

/// キャンバスの描画に使える領域 (物理px)。ステータスラインを除いた分。
///
/// ビューの倍率と位置を決めるのに [`crate::editor::Editor`] 側も要るので、
/// ここから渡せるようにしてある。
pub fn canvas_area(window: Size, scale: f64) -> Size {
    let status = status_height(scale);
    Size::new(window.width, (window.height - status).max(0.0))
}

pub struct Painter {
    font: Font,
    theme: Theme,
}

impl Painter {
    pub fn new() -> Result<Self, ReadError> {
        Ok(Self {
            font: Font::from_bytes(FONT_BYTES)?.with_fallback(crate::text::BUNDLED_BYTES)?,
            theme: Theme::default(),
        })
    }

    /// エディタの現在状態を `frame` に積む。ピクセルに落とすのは [`Frame::render`]。
    ///
    /// `window` はウィンドウの物理サイズ、`scale` は DPI 倍率。
    pub fn draw(&self, frame: &mut Frame, editor: &Editor, window: Size, scale: f64) {
        frame.fill(Affine::IDENTITY, self.theme.background, &window.to_rect());

        let status_height = (STATUS_HEIGHT * scale).round();
        // 倍率と位置はエディタ側が持つ (§4.1 の `zz` `zi` `zo`)。
        let view = editor.view;

        self.draw_canvas(frame, editor, view);
        self.draw_objects(frame, editor, view);
        self.draw_point_edit(frame, editor, view, scale);
        // 文字を打っているあいだは十字のカーソルの代わりに打つ位置を出す。
        if editor.mode() == Mode::Text {
            self.draw_typing(frame, editor, view, scale);
        } else {
            self.draw_cursor(frame, editor, view, scale);
        }
        self.draw_relative_ruler(frame, editor, view, scale);
        self.draw_hints(frame, editor, view, scale);
        self.draw_popup(frame, editor, window, status_height, scale);
        self.draw_status_line(frame, editor, window, status_height, scale);
    }

    fn stroke_shape(
        &self,
        frame: &mut Frame,
        transform: Affine,
        shape: &impl kurbo::Shape,
        style: &Style,
    ) {
        if let Some(fill) = style.fill {
            frame.fill(transform, fill, shape);
        }
        if let Some(stroke) = style.stroke {
            frame.stroke(&Stroke::new(style.stroke_width), transform, stroke, shape);
        }
    }
}

#[cfg(test)]
mod snapshot;

#[cfg(test)]
mod tests {
    use super::*;

    /// 描いた結果のうち、紙の色 (白) のピクセルの割合。
    fn paper_ratio(painter: &Painter, editor: &Editor, window: Size) -> f64 {
        let (width, height) = (window.width as u16, window.height as u16);
        let mut frame = Frame::with_level(width, height, vello_cpu::Level::baseline());
        frame.begin(width, height);
        painter.draw(&mut frame, editor, window, 1.0);
        let pixmap = frame.render();
        let white = pixmap
            .data()
            .iter()
            .filter(|p| (p.r, p.g, p.b) == (0xff, 0xff, 0xff))
            .count();
        white as f64 / pixmap.data().len() as f64
    }

    #[test]
    fn ズーム中でも描画できる() {
        let painter = Painter::new().expect("フォント読み込み");
        let mut editor = Editor::default();
        let window = Size::new(900.0, 700.0);
        editor.set_view_area(canvas_area(window, 1.0), 1.0);
        for keys in [":set ruler<CR>", "8zi", "16zo"] {
            crate::test_support::feed(&mut editor, keys);
            assert!(
                paper_ratio(&painter, &editor, window) > 0.0,
                "{keys} のあとに紙が描かれていない"
            );
        }
    }

    #[test]
    fn 極端に小さいウィンドウでも描画できる() {
        let painter = Painter::new().expect("フォント読み込み");
        let editor = Editor::default();
        paper_ratio(&painter, &editor, Size::new(1.0, 1.0));
    }
}

/// 1コマの描画時間を測る。`cargo test --release -- --ignored --nocapture 描画時間` で走らせる。
///
/// オブジェクト 1000 個 (パス・塗った矩形・楕円) を読み込み、細かいグリッドにして拡大した
/// 状態で、組み立て ([`Painter::draw`]) とピクセル化 ([`Frame::render`]) を合わせて測る。
#[cfg(test)]
mod bench {
    use std::fmt::Write as _;
    use std::time::Instant;

    use super::*;

    /// 再現できるよう、乱数ではなく決まった式で散らす。
    fn document_svg(count: usize) -> String {
        let mut svg = String::from(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"800\" height=\"600\" viewBox=\"0 0 800 600\">\n",
        );
        for i in 0..count {
            let t = i as f64;
            let x = 20.0 + (t * 37.0) % 700.0;
            let y = 20.0 + (t * 53.0) % 500.0;
            let w = 10.0 + (t * 7.0) % 70.0;
            let h = 10.0 + (t * 11.0) % 70.0;
            match i % 3 {
                0 => writeln!(
                    svg,
                    "<path d=\"M{x} {y} L{} {} L{} {} L{} {}\" fill=\"none\" stroke=\"#000000\" stroke-width=\"2\"/>",
                    x + w,
                    y + h / 2.0,
                    x + w / 3.0,
                    y + h,
                    x - w / 2.0,
                    y + h / 3.0
                ),
                1 => writeln!(
                    svg,
                    "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"#88aaee\" stroke=\"#000000\" stroke-width=\"2\"/>"
                ),
                _ => writeln!(
                    svg,
                    "<ellipse cx=\"{x}\" cy=\"{y}\" rx=\"{}\" ry=\"{}\" fill=\"none\" stroke=\"#cc3333\" stroke-width=\"2\"/>",
                    w / 2.0,
                    h / 2.0
                ),
            }
            .unwrap();
        }
        svg.push_str("</svg>\n");
        svg
    }

    fn measure(label: &str, keys: &str, window: Size) {
        let dir = crate::test_support::TempDir::new();
        let path = dir.file("bench.svg", document_svg(1000));
        let painter = Painter::new().unwrap();
        let mut editor = Editor::default();
        editor.set_view_area(canvas_area(window, 1.0), 1.0);
        let keys = format!(":e {}<CR>{keys}", path.display());
        crate::test_support::feed(&mut editor, &keys);
        assert_eq!(editor.document.leaf_count(), 1000);

        let (width, height) = (window.width as u16, window.height as u16);
        let mut frame = Frame::new(width, height);
        let frames = 30;
        let (mut draw, mut render) = (0.0, 0.0);
        for _ in 0..frames {
            let t = Instant::now();
            frame.begin(width, height);
            painter.draw(&mut frame, &editor, window, 1.0);
            let t1 = Instant::now();
            frame.render();
            draw += (t1 - t).as_secs_f64();
            render += t1.elapsed().as_secs_f64();
        }
        let ms = |s: f64| s * 1000.0 / f64::from(frames);
        println!(
            "{label}: {:.2}ms/コマ (組み立て {:.2}ms + ピクセル化 {:.2}ms)",
            ms(draw + render),
            ms(draw),
            ms(render)
        );
    }

    #[test]
    #[ignore = "計測用。release で手で走らせる"]
    fn 描画時間() {
        let window = Size::new(900.0, 700.0);
        measure("等倍", "", window);
        measure("gridwidth=4, 3zi", ":set gridwidth=4<CR>3zi", window);
        measure(
            "gridwidth=4, 3zi, 相対目盛り",
            ":set gridwidth=4<CR>3zi:set ruler<CR>",
            window,
        );
        measure("等倍, 1920x1080", "", Size::new(1920.0, 1080.0));
        measure(
            "gridwidth=4, 3zi, 1920x1080",
            ":set gridwidth=4<CR>3zi",
            Size::new(1920.0, 1080.0),
        );
    }
}
