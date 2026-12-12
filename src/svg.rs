//! ドキュメントの SVG 入出力 (仕様書 §4.4 の `:w` と `:e`)。
//!
//! 書き出しは自前。パスの `d` 属性は kurbo の [`BezPath::to_svg`] がそのまま出すので、
//! ここが組み立てるのは外側の要素だけで済む。
//!
//! 読み込みも自前。当初は usvg を使っていたが、usvg は `<rect>` や `<circle>` を
//! すべてパスへ均すため、vink が図形として書き出したものを開き直すとパスへ降格して
//! しまう。図形のまま往復させるには自前で読むしかない (§9)。

use std::fmt::Write as _;
use std::io;
use std::path::Path;

use vello::kurbo::{BezPath, Ellipse, Point, Rect, Size, Vec2};
use vello::peniko::Color;

use crate::document::{Document, Layer, RotatedRect, Shape, Style};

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
            let style = style_attrs(&object.style);
            // 矩形と楕円は専用の要素で出す。他のツールで図形として編集できる。
            let _ = match &object.shape {
                Shape::Path(path) => {
                    writeln!(out, "    <path d=\"{}\" {style}/>", path.to_svg())
                }
                Shape::Rect(rect) => writeln!(
                    out,
                    "    <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{} {style}/>",
                    number(rect.rect.x0),
                    number(rect.rect.y0),
                    number(rect.rect.width()),
                    number(rect.rect.height()),
                    rotate_attr(rect.rotation, rect.center())
                ),
                Shape::Ellipse(ellipse) => {
                    let center = ellipse.center();
                    let (radii, rotation) = ellipse.radii_and_rotation();
                    writeln!(
                        out,
                        "    <ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"{} {style}/>",
                        number(center.x),
                        number(center.y),
                        number(radii.x),
                        number(radii.y),
                        rotate_attr(rotation, center)
                    )
                }
            };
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

/// SVG ファイルを読み込む (§4.4 の `:e`)。
pub fn read_file(path: &Path) -> Result<Document, ReadError> {
    let text = std::fs::read_to_string(path).map_err(ReadError::Io)?;
    from_svg(&text)
}

/// SVG 文書からドキュメントを組み立てる。
///
/// 読み込みは自前で書いている。usvg は `<rect>` や `<circle>` をすべてパスへ均すので、
/// 図形として保存したものが開き直したときにパスへ降格してしまうため (§9)。
/// 代わりに扱えるのは素直な SVG に限られる。CSS や `use` の展開、`transform` の
/// 連鎖には対応しない。
pub fn from_svg(text: &str) -> Result<Document, ReadError> {
    let xml = roxmltree::Document::parse(text).map_err(ReadError::Parse)?;
    let root = xml.root_element();
    if !root.has_tag_name("svg") {
        return Err(ReadError::NotSvg);
    }

    let mut document = Document::default();
    if let (Some(width), Some(height)) = (
        root.attribute("width").and_then(parse_length),
        root.attribute("height").and_then(parse_length),
    ) {
        document.canvas = Size::new(width, height);
    } else if let Some(view_box) = root.attribute("viewBox").and_then(parse_view_box) {
        document.canvas = view_box;
    }

    // vink のレイヤーは1階層しかないので、入れ子のグループは平らに畳む。
    let mut layers: Vec<Layer> = Vec::new();
    for node in root.children().filter(roxmltree::Node::is_element) {
        if node.has_tag_name("g") {
            let name = node
                .attribute("id")
                .filter(|id| !id.is_empty())
                .map_or_else(|| format!("layer{}", layers.len()), str::to_owned);
            let mut layer = Layer::new(name);
            collect_shapes(node, &mut document, &mut layer);
            layers.push(layer);
        } else {
            // グループに入っていない図形は最初のレイヤーへまとめる。
            if layers.is_empty() {
                layers.push(Layer::new("layer0"));
            }
            let mut layer = layers.remove(0);
            append_shape(node, &mut document, &mut layer);
            layers.insert(0, layer);
        }
    }
    document.replace_layers(layers);
    Ok(document)
}

/// 要素を辿って図形を拾う。入れ子のグループは同じレイヤーへ畳む。
fn collect_shapes(parent: roxmltree::Node, document: &mut Document, layer: &mut Layer) {
    for node in parent.children().filter(roxmltree::Node::is_element) {
        if node.has_tag_name("g") {
            collect_shapes(node, document, layer);
        } else {
            append_shape(node, document, layer);
        }
    }
}

/// 図形1つを読み取ってレイヤーへ積む。扱えない要素は黙って飛ばす。
fn append_shape(node: roxmltree::Node, document: &mut Document, layer: &mut Layer) {
    let Some(shape) = parse_shape(node) else {
        return;
    };
    let object = document.new_object(shape, parse_style(node));
    layer.objects.push(object);
}

/// 要素から図形を読む。
fn parse_shape(node: roxmltree::Node) -> Option<Shape> {
    let attr = |name: &str| {
        node.attribute(name)
            .and_then(|v| v.trim().parse::<f64>().ok())
    };
    match node.tag_name().name() {
        "path" => {
            // `d` の解釈は kurbo に任せる。書き出しに使っている to_svg と対になる。
            let data = node.attribute("d")?;
            BezPath::from_svg(data).ok().map(Shape::Path)
        }
        "rect" => {
            let (width, height) = (attr("width")?, attr("height")?);
            let (x, y) = (attr("x").unwrap_or(0.0), attr("y").unwrap_or(0.0));
            Some(Shape::Rect(RotatedRect::new(
                Rect::new(x, y, x + width, y + height),
                rotation_of(node),
            )))
        }
        "ellipse" => {
            let center = Point::new(attr("cx").unwrap_or(0.0), attr("cy").unwrap_or(0.0));
            let radii = Vec2::new(attr("rx")?, attr("ry")?);
            Some(Shape::Ellipse(Ellipse::new(
                center,
                radii,
                rotation_of(node),
            )))
        }
        "circle" => {
            let center = Point::new(attr("cx").unwrap_or(0.0), attr("cy").unwrap_or(0.0));
            let r = attr("r")?;
            Some(Shape::Ellipse(Ellipse::new(center, Vec2::new(r, r), 0.0)))
        }
        "line" => {
            let mut path = BezPath::new();
            path.move_to(Point::new(attr("x1")?, attr("y1")?));
            path.line_to(Point::new(attr("x2")?, attr("y2")?));
            Some(Shape::Path(path))
        }
        "polyline" | "polygon" => {
            let points = parse_points(node.attribute("points")?);
            let (first, rest) = points.split_first()?;
            let mut path = BezPath::new();
            path.move_to(*first);
            for point in rest {
                path.line_to(*point);
            }
            if node.has_tag_name("polygon") {
                path.close_path();
            }
            Some(Shape::Path(path))
        }
        // テキストや画像は vink のドキュメントモデルに対応物がない (§3.1)。
        _ => None,
    }
}

/// `transform="rotate(deg cx cy)"` から回転角 (ラジアン) を読む。
///
/// 書き出した矩形と楕円を読み直すために要る。それ以外の変換には対応しない。
fn rotation_of(node: roxmltree::Node) -> f64 {
    let Some(transform) = node.attribute("transform") else {
        return 0.0;
    };
    let Some(rest) = transform.trim().strip_prefix("rotate(") else {
        return 0.0;
    };
    let Some(args) = rest.strip_suffix(')') else {
        return 0.0;
    };
    args.split([' ', ','])
        .find(|part| !part.is_empty())
        .and_then(|degrees| degrees.parse::<f64>().ok())
        .map_or(0.0, f64::to_radians)
}

/// `points="x,y x,y ..."` を読む。
fn parse_points(text: &str) -> Vec<Point> {
    let numbers: Vec<f64> = text
        .split([' ', ',', '\n', '\t'])
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect();
    // 端数 (対にならない最後の1つ) は捨てる。
    let (pairs, _) = numbers.as_chunks::<2>();
    pairs.iter().map(|&[x, y]| Point::new(x, y)).collect()
}

/// 線と塗りを読む。`none` は塗りなし、読めない指定は既定のままにする。
fn parse_style(node: roxmltree::Node) -> Style {
    let default = Style::default();
    Style {
        stroke: node
            .attribute("stroke")
            .and_then(parse_hex)
            .unwrap_or(default.stroke),
        stroke_width: node
            .attribute("stroke-width")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(default.stroke_width),
        fill: node.attribute("fill").and_then(parse_hex),
    }
}

/// `#RRGGBB` を読む。他の色表記には対応しない。
fn parse_hex(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some(Color::from_rgb8(byte(0)?, byte(2)?, byte(4)?))
}

/// `width="800"` のような長さを読む。単位付きは px 相当としてそのまま扱う。
fn parse_length(text: &str) -> Option<f64> {
    let trimmed = text.trim().trim_end_matches("px");
    trimmed.parse().ok().filter(|v: &f64| *v > 0.0)
}

/// `viewBox="0 0 800 600"` から大きさを読む。
fn parse_view_box(text: &str) -> Option<Size> {
    let values: Vec<f64> = text
        .split([' ', ','])
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect();
    match values.as_slice() {
        [_, _, width, height] if *width > 0.0 && *height > 0.0 => Some(Size::new(*width, *height)),
        _ => None,
    }
}

/// 読み込みに失敗した理由。
#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Parse(roxmltree::Error),
    /// ルート要素が `<svg>` でない。
    NotSvg,
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Parse(e) => write!(f, "{e}"),
            Self::NotSvg => f.write_str("not an SVG document"),
        }
    }
}

/// 線と塗りの属性。
///
/// 線の端と角は丸を明示する。vink の描画 (kurbo の `Stroke::new`) は丸で描くが、
/// SVG の既定は端が平ら (`butt`)・角が尖り (`miter`) なので、書かないと
/// 他のツールで開いたときに見た目が変わる。
fn style_attrs(style: &Style) -> String {
    let fill = match style.fill {
        Some(color) => hex(color),
        None => "none".to_owned(),
    };
    format!(
        "fill=\"{fill}\" stroke=\"{}\" stroke-width=\"{}\" \
         stroke-linecap=\"round\" stroke-linejoin=\"round\"",
        hex(style.stroke),
        style.stroke_width
    )
}

fn hex(color: Color) -> String {
    let c = color.to_rgba8();
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// 属性値に入ると困る文字を実体参照に置き換える。
/// 回転を `transform="rotate(deg cx cy)"` として書く。回転が無ければ空文字列。
///
/// `<rect>` も `<ellipse>` も自身の属性では傾きを表せないので、回転だけをここに出す。
/// 拡大縮小は width / height や rx / ry が吸収するため、線の太さは変わらない。
fn rotate_attr(rotation: f64, center: Point) -> String {
    if rotation.abs() < 1e-9 {
        return String::new();
    }
    format!(
        " transform=\"rotate({} {} {})\"",
        number(rotation.to_degrees()),
        number(center.x),
        number(center.y)
    )
}

/// 属性に出す数値。
///
/// 回転や拡大の結果をそのまま出すと `30.000000000000004` のような浮動小数の誤差が
/// 見えてしまう。小数6桁で丸めて末尾の 0 を落とす。グリッドは整数座標なので、
/// この精度で情報は落ちない。
fn number(value: f64) -> String {
    let text = format!("{value:.6}");
    match text.split_once('.') {
        Some(_) => {
            let trimmed = text.trim_end_matches('0').trim_end_matches('.');
            // `-0` は `0` と同じ位置なので、符号だけ残るのを避ける。
            if trimmed == "-0" { "0" } else { trimmed }.to_owned()
        }
        None => text,
    }
}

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

    #[test]
    fn 数値は浮動小数の誤差を落として出す() {
        assert_eq!(number(30.000_000_000_000_004), "30");
        assert_eq!(number(63.999_999_999_999_99), "64");
        assert_eq!(number(400.0), "400");
        assert_eq!(number(12.5), "12.5");
        assert_eq!(number(-0.000_000_1), "0");
        assert_eq!(number(-8.25), "-8.25");
    }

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
        // 描画と同じく、線の端と角は丸 (SVG の既定は平らと尖り)。
        assert!(svg.contains("stroke-linecap=\"round\" stroke-linejoin=\"round\""));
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
    fn 書き出したものを読み直せる() {
        let source = document_with_line();
        let document = from_svg(&to_svg(&source)).expect("読み込めるはず");

        assert_eq!(document.canvas, source.canvas);
        assert_eq!(document.object_count(), 1);
        let shape = &document.object_at_z(0).unwrap().shape;
        assert!(matches!(shape, Shape::Path(_)));
        assert_eq!(shape.to_path().to_svg(), "M8,16 L24,16");
    }

    #[test]
    fn スタイルも読み直せる() {
        let mut source = Document::default();
        let mut path = BezPath::new();
        path.move_to(Point::ZERO);
        path.line_to(Point::new(40.0, 0.0));
        let style = Style {
            stroke: Color::from_rgb8(0x12, 0x34, 0x56),
            stroke_width: 3.0,
            fill: Some(Color::from_rgb8(0xab, 0xcd, 0xef)),
        };
        let object = source.new_object(Shape::Path(path), style);
        let placement = source.append_placement(object);
        source.insert_placement(&placement);

        let document = from_svg(&to_svg(&source)).unwrap();
        assert_eq!(document.object_at_z(0).unwrap().style, style);
    }

    #[test]
    fn 矩形は矩形のまま読み込まれる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80">
             <rect x="10" y="20" width="30" height="40" fill="none" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert_eq!(document.canvas, Size::new(100.0, 80.0));
        assert_eq!(document.object_count(), 1);
        assert_eq!(
            document.object_at_z(0).unwrap().shape,
            Shape::rect(Rect::new(10.0, 20.0, 40.0, 60.0))
        );
    }

    #[test]
    fn 円は楕円として読み込まれる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <circle cx="50" cy="40" r="12" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let bounds = document.object_at_z(0).unwrap().bounding_box();
        assert_eq!(bounds, Rect::new(38.0, 28.0, 62.0, 52.0));
    }

    #[test]
    fn 矩形と楕円は往復しても種別が保たれる() {
        let mut source = Document::default();
        let style = Style::default();
        let rect = source.new_object(Shape::rect(Rect::new(8.0, 16.0, 40.0, 32.0)), style);
        let ellipse = source.new_object(
            Shape::Ellipse(Ellipse::new(
                Point::new(60.0, 60.0),
                Vec2::new(20.0, 10.0),
                0.0,
            )),
            style,
        );
        let mut layer = Layer::new("layer0");
        layer.objects.push(rect);
        layer.objects.push(ellipse);
        source.replace_layers(vec![layer]);

        let document = from_svg(&to_svg(&source)).expect("読み込めるはず");
        assert_eq!(document.object_count(), 2);
        assert_eq!(
            document.object_at_z(0).unwrap().shape,
            Shape::rect(Rect::new(8.0, 16.0, 40.0, 32.0))
        );
        assert!(matches!(
            document.object_at_z(1).unwrap().shape,
            Shape::Ellipse(_)
        ));
        assert_eq!(
            document.object_at_z(1).unwrap().bounding_box(),
            Rect::new(40.0, 50.0, 80.0, 70.0)
        );
    }

    #[test]
    fn 回転した矩形も往復する() {
        let mut source = Document::default();
        let object = source.new_object(
            Shape::Rect(RotatedRect::new(
                Rect::new(80.0, 80.0, 160.0, 120.0),
                std::f64::consts::FRAC_PI_6,
            )),
            Style::default(),
        );
        let mut layer = Layer::new("layer0");
        layer.objects.push(object);
        source.replace_layers(vec![layer]);

        let text = to_svg(&source);
        assert!(text.contains("<rect"), "矩形のまま出るはず: {text}");
        assert!(
            text.contains("transform=\"rotate(30"),
            "回転が出るはず: {text}"
        );

        let document = from_svg(&text).expect("読み込めるはず");
        let Shape::Rect(rect) = document.object_at_z(0).unwrap().shape else {
            panic!("矩形のまま戻るはず");
        };
        assert!((rect.rotation - std::f64::consts::FRAC_PI_6).abs() < 1e-9);
        assert!((rect.rect.width() - 80.0).abs() < 1e-9);
        assert!((rect.rect.height() - 40.0).abs() < 1e-9);
    }

    #[test]
    fn 回転した楕円も往復する() {
        let mut source = Document::default();
        let object = source.new_object(
            Shape::Ellipse(Ellipse::new(
                Point::new(50.0, 50.0),
                Vec2::new(30.0, 10.0),
                std::f64::consts::FRAC_PI_4,
            )),
            Style::default(),
        );
        let mut layer = Layer::new("layer0");
        layer.objects.push(object);
        source.replace_layers(vec![layer]);

        let document = from_svg(&to_svg(&source)).expect("読み込めるはず");
        let Shape::Ellipse(ellipse) = document.object_at_z(0).unwrap().shape else {
            panic!("楕円のまま戻るはず");
        };
        let (radii, rotation) = ellipse.radii_and_rotation();
        assert!((radii.x - 30.0).abs() < 1e-9);
        assert!((radii.y - 10.0).abs() < 1e-9);
        assert!((rotation - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
    }

    #[test]
    fn polygonは閉じたパスになる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <polygon points="0,0 10,0 10,10" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert_eq!(
            document.object_at_z(0).unwrap().shape.to_path().to_svg(),
            "M0,0 L10,0 L10,10 Z"
        );
    }

    #[test]
    fn 大きさはviewboxからも読める() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 480"></svg>"##;
        assert_eq!(from_svg(svg).unwrap().canvas, Size::new(640.0, 480.0));
    }

    #[test]
    fn 入れ子のグループは平らに畳まれる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <g id="outer">
               <path d="M0,0 L10,10" stroke="#000000"/>
               <g><path d="M20,20 L30,30" stroke="#000000"/></g>
             </g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert_eq!(document.layers().len(), 1);
        assert_eq!(document.object_count(), 2);
    }

    #[test]
    fn 壊れたsvgはエラーになる() {
        assert!(from_svg("not svg at all").is_err());
    }

    #[test]
    fn 色は6桁のhexになる() {
        assert_eq!(hex(Color::BLACK), "#000000");
        assert_eq!(hex(Color::from_rgb8(0x12, 0xab, 0xff)), "#12abff");
    }
}
