//! ドキュメントの SVG 書き出し (仕様書 §4.4 の `:w`)。
//!
//! パスの `d` 属性は kurbo の [`BezPath::to_svg`] がそのまま出してくれるので、
//! ここが組み立てるのは外側の要素だけで済む。読み込み (`:e` / M6) は構文解析が要るので、
//! そのときに §2 が指定する usvg を入れる。

use std::fmt::Write as _;
use std::io;
use std::path::Path;

use vello::peniko::Color;

use crate::document::{Document, Shape, Style};

/// SVG 文書として直列化する。
pub fn to_svg(document: &Document) -> String {
    let width = document.canvas.width;
    let height = document.canvas.height;
    let mut out = String::new();

    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\">"
    );

    for layer in document.layers() {
        let _ = writeln!(out, "  <g id=\"{}\">", escape(&layer.name));
        for object in &layer.objects {
            match &object.shape {
                Shape::Path(path) => {
                    let _ = writeln!(
                        out,
                        "    <path d=\"{}\" {}/>",
                        path.to_svg(),
                        style_attrs(&object.style)
                    );
                }
            }
        }
        out.push_str("  </g>\n");
    }

    out.push_str("</svg>\n");
    out
}

/// SVG 文書としてファイルに書き出す。
pub fn write_file(document: &Document, path: &Path) -> io::Result<()> {
    std::fs::write(path, to_svg(document))
}

fn style_attrs(style: &Style) -> String {
    let fill = match style.fill {
        Some(color) => hex(color),
        None => "none".to_owned(),
    };
    format!(
        "fill=\"{fill}\" stroke=\"{}\" stroke-width=\"{}\"",
        hex(style.stroke),
        style.stroke_width
    )
}

fn hex(color: Color) -> String {
    let c = color.to_rgba8();
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// 属性値に入ると困る文字を実体参照に置き換える。
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::kurbo::{BezPath, Point};

    fn document_with_line() -> Document {
        let mut document = Document::default();
        let mut path = BezPath::new();
        path.move_to(Point::new(8.0, 16.0));
        path.line_to(Point::new(24.0, 16.0));
        let object = document.new_object(Shape::Path(path), Style::default());
        let placement = document.append_placement(object);
        document.insert_placement(&placement);
        document
    }

    #[test]
    fn 空のドキュメントでも妥当な骨格を出す() {
        let svg = to_svg(&Document::default());
        assert!(svg.starts_with("<?xml"));
        assert!(svg.contains("xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.contains("width=\"800\" height=\"600\""));
        assert!(svg.contains("viewBox=\"0 0 800 600\""));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert!(!svg.contains("<path"));
    }

    #[test]
    fn パスがd属性として出る() {
        let svg = to_svg(&document_with_line());
        assert!(
            svg.contains("<path d=\"M8,16 L24,16\""),
            "実際の出力:\n{svg}"
        );
    }

    #[test]
    fn 既定のスタイルは線のみで塗りなし() {
        let svg = to_svg(&document_with_line());
        assert!(svg.contains("fill=\"none\""));
        assert!(svg.contains("stroke=\"#000000\""));
        assert!(svg.contains("stroke-width=\"2\""));
    }

    #[test]
    fn レイヤーはグループになる() {
        let svg = to_svg(&Document::default());
        assert_eq!(svg.matches("<g ").count(), 1);
        assert_eq!(svg.matches("</g>").count(), 1);
    }

    #[test]
    fn 属性に入ると困る文字を退避する() {
        assert_eq!(escape("a&b<c>\"d\""), "a&amp;b&lt;c&gt;&quot;d&quot;");
    }

    #[test]
    fn 色は6桁のhexになる() {
        assert_eq!(hex(Color::BLACK), "#000000");
        assert_eq!(hex(Color::from_rgb8(0x12, 0xab, 0xff)), "#12abff");
    }
}
