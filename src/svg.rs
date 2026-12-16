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

use kurbo::{Affine, BezPath, Ellipse, Point, Rect, Size, Vec2};
use peniko::Color;

use crate::document::{Document, Group, Node, Object, Rigid, Shape, Style};

/// SVG 文書として直列化する。
///
/// レイヤーとグループは `<g>` の入れ子になる。グループの変換は
/// `transform="translate(..) rotate(..)"` で出す (§9)。スタイルは葉の要素ごとに全部書き、
/// `<g>` には書かない。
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
        write_group(&mut out, layer, 1);
    }
    out.push_str("</svg>\n");
    out
}

/// グループ (レイヤーを含む) を `<g>` として書く。
fn write_group(out: &mut String, group: &Group, depth: usize) {
    let indent = "  ".repeat(depth);
    let id = group
        .name
        .as_deref()
        .map(|name| format!(" id=\"{}\"", escape(name)))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "{indent}<g{id}{}>",
        group_transform_attr(group.transform)
    );
    for child in &group.children {
        match child {
            Node::Object(object) => write_object(out, object, depth + 1),
            Node::Group(group) => write_group(out, group, depth + 1),
        }
    }
    let _ = writeln!(out, "{indent}</g>");
}

/// オブジェクト1つを書く。形は親のグループの内側の座標のまま出す。
fn write_object(out: &mut String, object: &Object, depth: usize) {
    let indent = "  ".repeat(depth);
    let style = style_attrs(&object.style);
    // 矩形と楕円は専用の要素で出す。他のツールで図形として編集できる。
    let _ = match &object.shape {
        Shape::Path(path) => {
            writeln!(out, "{indent}<path d=\"{}\" {style}/>", path.to_svg())
        }
        Shape::Rect(rect) => writeln!(
            out,
            "{indent}<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{} {style}/>",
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
                "{indent}<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"{} {style}/>",
                number(center.x),
                number(center.y),
                number(radii.x),
                number(radii.y),
                rotate_attr(rotation, center)
            )
        }
    };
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
/// 代わりに扱えるのは素直な SVG に限られる。CSS や `use` の展開には対応しない。
///
/// `<svg>` 直下の `<g>` がレイヤー、その中の `<g>` がグループになる。`transform` は
/// 剛体の部分をグループに持たせ、残り (拡大縮小・せん断) は子の座標へ焼き込む (§9)。
/// 線と塗りの属性は `<g>` から子へ継承する。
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

    // `<svg>` に書いた線と塗りも子へ継承する。何も書いていなければ SVG の初期値
    // (塗りは黒、線は無し、線の太さは 1) から始める。vink の新しく描くものの既定
    // (ペン) を当てると、他のツールで作ったファイルの見た目が変わってしまう (§9)。
    let base = parse_style(root, &SVG_INITIAL_STYLE);
    let mut layers: Vec<Group> = Vec::new();
    for node in root.children().filter(roxmltree::Node::is_element) {
        if node.has_tag_name("g") {
            let name = node
                .attribute("id")
                .filter(|id| !id.is_empty())
                .map_or_else(|| format!("layer{}", layers.len()), str::to_owned);
            let mut layer = document.new_layer(name);
            let (rigid, rest) = Rigid::split(parse_transform(node.attribute("transform")));
            layer.transform = rigid;
            let style = parse_style(node, &base);
            layer.children = read_children(node, &mut document, &style, rest);
            layers.push(layer);
        } else if let Some(read) = read_node(node, &mut document, &base, Affine::IDENTITY) {
            // グループに入っていない図形は最初のレイヤーへまとめる。
            if layers.is_empty() {
                layers.push(document.new_layer("layer0"));
            }
            layers[0].push(read);
        }
    }
    document.replace_layers(layers);
    Ok(document)
}

/// SVG の線と塗りの初期値。属性が何も書かれていない要素はこう描かれる。
const SVG_INITIAL_STYLE: Style = Style {
    stroke: None,
    stroke_width: 1.0,
    fill: Some(Color::BLACK),
};

/// 子の要素を読む。`bake` は親が自分の変換に持てなかった残りで、子の座標へ焼き込む。
fn read_children(
    parent: roxmltree::Node,
    document: &mut Document,
    inherited: &Style,
    bake: Affine,
) -> Vec<Node> {
    parent
        .children()
        .filter(roxmltree::Node::is_element)
        .filter_map(|node| read_node(node, document, inherited, bake))
        .collect()
}

/// 要素1つを読む。扱えない要素と、扱えるものを1つも含まないグループは黙って飛ばす。
///
/// 図形の `transform` は形へ焼き込む。拡大縮小が入っていれば線幅も同じ割合で太らせ、
/// 他のツールでの見た目を保つ (vink のグループは拡大縮小を持てないので、焼き込むと
/// 線幅だけが元のままになるため / §9)。
fn read_node(
    node: roxmltree::Node,
    document: &mut Document,
    inherited: &Style,
    bake: Affine,
) -> Option<Node> {
    let mut style = parse_style(node, inherited);
    let affine = bake * parse_transform(node.attribute("transform"));
    if node.has_tag_name("g") {
        let (rigid, rest) = Rigid::split(affine);
        let mut group = document.new_group(rigid);
        group.name = node
            .attribute("id")
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        group.children = read_children(node, document, &style, rest);
        return (!group.children.is_empty()).then_some(Node::Group(group));
    }
    let mut shape = parse_shape(node)?;
    if affine != Affine::IDENTITY {
        shape = shape.transformed(affine);
        let factor = affine.determinant().abs().sqrt();
        if (factor - 1.0).abs() > 1e-9 {
            style.stroke_width *= factor;
        }
    }
    Some(Node::Object(document.new_object(shape, style)))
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
            Some(Shape::rect(Rect::new(x, y, x + width, y + height)))
        }
        "ellipse" => {
            let center = Point::new(attr("cx").unwrap_or(0.0), attr("cy").unwrap_or(0.0));
            let radii = Vec2::new(attr("rx")?, attr("ry")?);
            Some(Shape::Ellipse(Ellipse::new(center, radii, 0.0)))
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

/// `transform` 属性を1つのアフィン変換に読む。
///
/// `matrix` `translate` `scale` `rotate` `skewX` `skewY` の並びを左から掛ける (SVG と同じ)。
/// 読めない関数や引数の数が合わないものが1つでもあれば、属性全体を無視する。半端に
/// 当てると、元の図とも何もしない場合とも違う位置に落ちるため。
fn parse_transform(text: Option<&str>) -> Affine {
    let Some(mut rest) = text else {
        return Affine::IDENTITY;
    };
    let mut result = Affine::IDENTITY;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            return result;
        }
        let (Some(open), Some(close)) = (rest.find('('), rest.find(')')) else {
            return Affine::IDENTITY;
        };
        if close < open {
            return Affine::IDENTITY;
        }
        let name = rest[..open].trim();
        let args: Option<Vec<f64>> = rest[open + 1..close]
            .split([' ', ',', '\n', '\t'])
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().ok())
            .collect();
        rest = &rest[close + 1..];
        let Some(args) = args else {
            return Affine::IDENTITY;
        };
        let step = match (name, args.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => Affine::new([a, b, c, d, e, f]),
            ("translate", &[x]) => Affine::translate((x, 0.0)),
            ("translate", &[x, y]) => Affine::translate((x, y)),
            ("scale", &[s]) => Affine::scale(s),
            ("scale", &[x, y]) => Affine::scale_non_uniform(x, y),
            ("rotate", &[degrees]) => Affine::rotate(degrees.to_radians()),
            ("rotate", &[degrees, x, y]) => {
                Affine::rotate_about(degrees.to_radians(), Point::new(x, y))
            }
            ("skewX", &[degrees]) => Affine::skew(degrees.to_radians().tan(), 0.0),
            ("skewY", &[degrees]) => Affine::skew(0.0, degrees.to_radians().tan()),
            _ => return Affine::IDENTITY,
        };
        result *= step;
    }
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

/// 線と塗りを読む。書いていない指定は親 (`inherited`) から継承する (§9)。
///
/// 指定は属性 (`fill="#..."`) と `style` 属性 (`style="fill:#...;stroke-width:2"`) の両方から
/// 読み、両方にあれば `style` を優先する (SVG の規則。Inkscape は既定で `style` に書く)。
/// `style` は「名前: 値」の並びとしてだけ読み、CSS のセレクタや `!important` は扱わない。
/// 色は svgtypes で読むので、`#abc`、`rgb(...)`、`black` のような名前も通る。読めない指定と
/// グラデーションなどの参照 (`url(#...)`、代わりの色があればそれ) は継承した値のままにする。
fn parse_style(node: roxmltree::Node, inherited: &Style) -> Style {
    let declarations = style_declarations(node);
    let value = |name: &str| {
        declarations
            .iter()
            .rev()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| *value)
            .or_else(|| node.attribute(name))
    };
    Style {
        stroke: value("stroke")
            .and_then(parse_paint)
            .unwrap_or(inherited.stroke),
        stroke_width: value("stroke-width")
            .and_then(parse_length)
            .unwrap_or(inherited.stroke_width),
        fill: value("fill")
            .and_then(parse_paint)
            .unwrap_or(inherited.fill),
    }
}

/// `style` 属性を「名前: 値」の並びに分ける。
fn style_declarations<'a>(node: roxmltree::Node<'a, 'a>) -> Vec<(&'a str, &'a str)> {
    node.attribute("style")
        .map(|style| {
            style
                .split(';')
                .filter_map(|declaration| {
                    let (name, value) = declaration.split_once(':')?;
                    Some((name.trim(), value.trim()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 塗りや線の指定を読む。`Some(None)` は「無し」、`None` は読めない (継承した値のまま)。
fn parse_paint(text: &str) -> Option<Option<Color>> {
    use svgtypes::{Paint, PaintFallback};
    let rgb = |c: svgtypes::Color| Color::from_rgb8(c.red, c.green, c.blue);
    match Paint::from_str(text.trim()).ok()? {
        Paint::None => Some(None),
        Paint::Color(color) => Some(Some(rgb(color))),
        Paint::FuncIRI(_, Some(PaintFallback::Color(color))) => Some(Some(rgb(color))),
        Paint::FuncIRI(_, Some(PaintFallback::None)) => Some(None),
        // inherit・currentColor・参照先だけのもの・context-* は、継承した値のまま。
        _ => None,
    }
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
    let paint = |color: Option<Color>| color.map_or_else(|| "none".to_owned(), hex);
    format!(
        "fill=\"{}\" stroke=\"{}\" stroke-width=\"{}\" \
         stroke-linecap=\"round\" stroke-linejoin=\"round\"",
        paint(style.fill),
        paint(style.stroke),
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

/// グループの変換を `transform="translate(x y) rotate(deg)"` として書く。恒等なら空文字列。
///
/// [`Rigid`] は「原点まわりに回してから平行移動」なので、SVG の変換の並び (左から掛ける)
/// では `translate` が先になる。0 の部分は省く。
fn group_transform_attr(transform: Rigid) -> String {
    let mut parts = Vec::new();
    if transform.offset != Vec2::ZERO {
        parts.push(format!(
            "translate({} {})",
            number(transform.offset.x),
            number(transform.offset.y)
        ));
    }
    if transform.angle != 0.0 {
        parts.push(format!("rotate({})", number(transform.angle.to_degrees())));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" transform=\"{}\"", parts.join(" "))
    }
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
    use crate::document::RotatedRect;
    use kurbo::{BezPath, Point};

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
        for placement in document.append_placements(vec![object.into()]) {
            document.insert_placement(&placement);
        }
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
        assert_eq!(document.leaf_count(), 1);
        let shape = &document.nth_leaf(0).unwrap().shape;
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
            stroke: Some(Color::from_rgb8(0x12, 0x34, 0x56)),
            stroke_width: 3.0,
            fill: Some(Color::from_rgb8(0xab, 0xcd, 0xef)),
        };
        let object = source.new_object(Shape::Path(path), style);
        for placement in source.append_placements(vec![object.into()]) {
            source.insert_placement(&placement);
        }

        let document = from_svg(&to_svg(&source)).unwrap();
        assert_eq!(document.nth_leaf(0).unwrap().style, style);
    }

    #[test]
    fn 矩形は矩形のまま読み込まれる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80">
             <rect x="10" y="20" width="30" height="40" fill="none" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert_eq!(document.canvas, Size::new(100.0, 80.0));
        assert_eq!(document.leaf_count(), 1);
        assert_eq!(
            document.nth_leaf(0).unwrap().shape,
            Shape::rect(Rect::new(10.0, 20.0, 40.0, 60.0))
        );
    }

    #[test]
    fn 円は楕円として読み込まれる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <circle cx="50" cy="40" r="12" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let bounds = document.nth_leaf(0).unwrap().bounding_box();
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
        let mut layer = source.new_layer("layer0");
        layer.push(rect);
        layer.push(ellipse);
        source.replace_layers(vec![layer]);

        let document = from_svg(&to_svg(&source)).expect("読み込めるはず");
        assert_eq!(document.leaf_count(), 2);
        assert_eq!(
            document.nth_leaf(0).unwrap().shape,
            Shape::rect(Rect::new(8.0, 16.0, 40.0, 32.0))
        );
        assert!(matches!(
            document.nth_leaf(1).unwrap().shape,
            Shape::Ellipse(_)
        ));
        assert_eq!(
            document.nth_leaf(1).unwrap().bounding_box(),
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
        let mut layer = source.new_layer("layer0");
        layer.push(object);
        source.replace_layers(vec![layer]);

        let text = to_svg(&source);
        assert!(text.contains("<rect"), "矩形のまま出るはず: {text}");
        assert!(
            text.contains("transform=\"rotate(30"),
            "回転が出るはず: {text}"
        );

        let document = from_svg(&text).expect("読み込めるはず");
        let Shape::Rect(rect) = document.nth_leaf(0).unwrap().shape else {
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
        let mut layer = source.new_layer("layer0");
        layer.push(object);
        source.replace_layers(vec![layer]);

        let document = from_svg(&to_svg(&source)).expect("読み込めるはず");
        let Shape::Ellipse(ellipse) = document.nth_leaf(0).unwrap().shape else {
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
            document.nth_leaf(0).unwrap().shape.to_path().to_svg(),
            "M0,0 L10,0 L10,10 Z"
        );
    }

    #[test]
    fn 大きさはviewboxからも読める() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 480"></svg>"##;
        assert_eq!(from_svg(svg).unwrap().canvas, Size::new(640.0, 480.0));
    }

    /// 葉の代表点をキャンバス座標で z順に。
    fn anchors(document: &Document) -> Vec<Point> {
        document.leaves().map(|leaf| leaf.anchor()).collect()
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    #[test]
    fn 入れ子のグループは木として読まれる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <g id="outer">
               <path d="M0,0 L10,10" stroke="#000000"/>
               <g id="inner"><path d="M20,20 L30,30" stroke="#000000"/></g>
             </g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert_eq!(document.layers().count(), 1);
        assert_eq!(document.leaf_count(), 2);
        let layer = document.layers().next().unwrap();
        assert_eq!(layer.name.as_deref(), Some("outer"));
        assert!(matches!(layer.children[0], Node::Object(_)));
        let Node::Group(inner) = &layer.children[1] else {
            panic!("2つめはグループ: {:?}", layer.children[1]);
        };
        assert_eq!(inner.name.as_deref(), Some("inner"));
        assert_eq!(inner.children.len(), 1);
    }

    #[test]
    fn グループの剛体変換はグループが持ち中の図形は図形のまま() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0">
               <g transform="translate(100 50) rotate(90)">
                 <rect x="0" y="0" width="20" height="10" stroke="#000000"/>
               </g>
             </g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let layer = document.layers().next().unwrap();
        let Node::Group(group) = &layer.children[0] else {
            panic!("グループのまま");
        };
        assert!((group.transform.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(group.transform.offset, Vec2::new(100.0, 50.0));
        let Node::Object(rect) = &group.children[0] else {
            panic!("葉");
        };
        // 内側の座標は書いたまま。
        assert_eq!(rect.shape, Shape::rect(Rect::new(0.0, 0.0, 20.0, 10.0)));
        // キャンバスでは (0,0) が (100,50) に、横の辺が下向きになる。
        let leaf = document.leaves().next().unwrap();
        assert!(close(leaf.anchor(), Point::new(100.0, 50.0)));
        let b = leaf.bounding_box();
        assert!((b.width() - 10.0).abs() < 1e-9 && (b.height() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn 入れ子のグループと変換が往復する() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300">
             <g id="base">
               <path d="M8,8 L40,8" stroke="#112233"/>
               <g transform="translate(200 100) rotate(30)">
                 <rect x="-16" y="-8" width="32" height="16" stroke="#000000"/>
                 <g transform="rotate(-45)">
                   <ellipse cx="40" cy="0" rx="12" ry="6" stroke="#000000"/>
                   <path d="M0,0 L0,24" stroke="#000000"/>
                 </g>
               </g>
             </g>
             <g id="top" transform="translate(5 0)"><path d="M0,0 L8,8" stroke="#000000"/></g>
           </svg>"##;
        let first = from_svg(svg).unwrap();
        let written = to_svg(&first);
        assert!(
            written.contains("<g transform=\"translate(200 100) rotate(30)\">"),
            "{written}"
        );
        assert!(
            written.contains("<g transform=\"rotate(-45)\">"),
            "{written}"
        );
        assert!(
            written.contains("<g id=\"top\" transform=\"translate(5 0)\">"),
            "{written}"
        );
        let second = from_svg(&written).unwrap();
        // 書き直しても同じ文字列になる (木の形・変換・図形の種類がそのまま戻る)。
        assert_eq!(to_svg(&second), written);
        let (a, b) = (anchors(&first), anchors(&second));
        assert_eq!(a.len(), 5);
        for (p, q) in a.iter().zip(&b) {
            assert!(close(*p, *q), "{p:?} / {q:?}");
        }
        assert!(matches!(second.nth_leaf(1).unwrap().shape, Shape::Rect(_)));
        assert!(matches!(
            second.nth_leaf(2).unwrap().shape,
            Shape::Ellipse(_)
        ));
    }

    #[test]
    fn matrixは剛体の部分と残りに分けて残りを子へ焼き込む() {
        // 2倍に拡大してから 90° 回して (50, 60) へ運ぶ行列。
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0">
               <g transform="matrix(0 2 -2 0 50 60)">
                 <path d="M0,0 L10,0" stroke="#000000" stroke-width="1"/>
                 <rect x="10" y="10" width="10" height="5" stroke="#000000"/>
               </g>
             </g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let layer = document.layers().next().unwrap();
        let Node::Group(group) = &layer.children[0] else {
            panic!("グループのまま");
        };
        // 剛体の部分 (90° と平行移動) はグループが持つ。
        assert!((group.transform.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(group.transform.offset, Vec2::new(50.0, 60.0));
        // 拡大は子の座標へ焼き込み、線幅も同じ割合で太らせる (見た目を保つ)。
        let Node::Object(path) = &group.children[0] else {
            panic!()
        };
        assert!((path.bounding_box().width() - 20.0).abs() < 1e-9);
        assert!((path.style.stroke_width - 2.0).abs() < 1e-9);
        let Node::Object(rect) = &group.children[1] else {
            panic!()
        };
        assert!(
            matches!(rect.shape, Shape::Rect(_)),
            "均等な拡大では矩形のまま"
        );
        // キャンバスでの位置は SVG の意味どおり: (10, 0) → (50, 80)。
        let leaf = document.leaves().next().unwrap();
        assert!(close(leaf.object.anchor(), Point::ZERO));
        assert!(close(
            leaf.world() * Point::new(20.0, 0.0),
            Point::new(50.0, 80.0)
        ));
    }

    #[test]
    fn せん断のある変換を受けた矩形はパスになる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0"><g transform="skewX(30)">
               <rect x="0" y="0" width="10" height="10" stroke="#000000"/>
             </g></g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert!(matches!(
            document.nth_leaf(0).unwrap().shape,
            Shape::Path(_)
        ));
    }

    #[test]
    fn 読めないtransformは属性ごと無視する() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0"><g transform="translate(10 10) wobble(3)">
               <path d="M0,0 L10,0" stroke="#000000"/>
             </g></g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert!(close(anchors(&document)[0], Point::ZERO));
    }

    #[test]
    fn 図形のtransformは形へ焼き込む() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <path d="M0,0 L10,0" transform="translate(20 30) scale(3)" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let object = document.nth_leaf(0).unwrap();
        assert_eq!(object.bounding_box(), Rect::new(20.0, 30.0, 50.0, 30.0));
        // 書いていない線の太さは SVG の初期値 1 で、拡大の3倍が焼き込まれる。
        assert!((object.style.stroke_width - 3.0).abs() < 1e-9);
    }

    #[test]
    fn 線と塗りはグループから継承する() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200" stroke-width="5">
             <g id="layer0" stroke="#ff0000" fill="#00ff00">
               <path d="M0,0 L10,0"/>
               <g stroke="#0000ff">
                 <path d="M0,10 L10,10"/>
                 <path d="M0,20 L10,20" fill="none" stroke-width="1"/>
               </g>
             </g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let styles: Vec<Style> = document.objects().map(|o| o.style).collect();
        let red = Color::from_rgb8(0xff, 0, 0);
        let green = Color::from_rgb8(0, 0xff, 0);
        let blue = Color::from_rgb8(0, 0, 0xff);
        assert_eq!(
            styles,
            vec![
                Style {
                    stroke: Some(red),
                    stroke_width: 5.0,
                    fill: Some(green)
                },
                Style {
                    stroke: Some(blue),
                    stroke_width: 5.0,
                    fill: Some(green)
                },
                Style {
                    stroke: Some(blue),
                    stroke_width: 1.0,
                    fill: None
                },
            ]
        );
    }

    #[test]
    fn 何も読めないグループは作らない() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0"><g><text>hi</text></g><path d="M0,0 L10,0"/></g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let layer = document.layers().next().unwrap();
        assert_eq!(layer.children.len(), 1);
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

    fn styles_of(svg: &str) -> Vec<Style> {
        from_svg(svg).unwrap().objects().map(|o| o.style).collect()
    }

    #[test]
    fn 何も書いていない図形はsvgの初期値で読む() {
        // 塗りは黒、線は無し、線の太さは 1。vink のペンの既定を当てると見た目が変わる。
        let styles = styles_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <circle cx="50" cy="50" r="20"/>
               </svg>"##,
        );
        assert_eq!(
            styles,
            vec![Style {
                stroke: None,
                stroke_width: 1.0,
                fill: Some(Color::BLACK),
            }]
        );
    }

    #[test]
    fn style属性を読み属性より優先する() {
        let styles = styles_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <path d="M0,0 L10,0" stroke="#0000ff" style="fill:none;stroke:#ff0000;stroke-width:6px"/>
               </svg>"##,
        );
        assert_eq!(styles[0].stroke, Some(Color::from_rgb8(255, 0, 0)));
        assert_eq!(styles[0].stroke_width, 6.0);
        assert_eq!(styles[0].fill, None);
    }

    #[test]
    fn gのstyle属性も子へ継承する() {
        let styles = styles_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <g style="fill:none;stroke:#00ff00;stroke-width:2">
                   <path d="M0,0 L10,0"/>
                   <path d="M0,10 L10,10" style="stroke:none"/>
                 </g>
               </svg>"##,
        );
        assert_eq!(styles[0].stroke, Some(Color::from_rgb8(0, 255, 0)));
        assert_eq!(styles[0].fill, None);
        assert_eq!(styles[1].stroke, None, "子の style で線を消せる");
    }

    #[test]
    fn いろいろな色の書き方を読む() {
        let styles = styles_of(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <path d="M0,0 L1,0" fill="red"/>
                 <path d="M0,0 L1,0" fill="#0f0"/>
                 <path d="M0,0 L1,0" fill="rgb(0, 0, 255)"/>
                 <path d="M0,0 L1,0" fill="url(#gradient) #123456"/>
                 <path d="M0,0 L1,0" fill="url(#gradient)"/>
               </svg>"##,
        );
        let fills: Vec<Option<Color>> = styles.iter().map(|s| s.fill).collect();
        assert_eq!(
            fills,
            vec![
                Some(Color::from_rgb8(255, 0, 0)),
                Some(Color::from_rgb8(0, 255, 0)),
                Some(Color::from_rgb8(0, 0, 255)),
                Some(Color::from_rgb8(0x12, 0x34, 0x56)),
                // 参照先しか無いもの (グラデーション) は読めないので、継承した初期値の黒。
                Some(Color::BLACK),
            ]
        );
    }

    #[test]
    fn 線の無しも往復する() {
        let mut document = Document::default();
        let mut path = BezPath::new();
        path.move_to(Point::ZERO);
        path.line_to(Point::new(10.0, 10.0));
        let style = Style {
            stroke: None,
            stroke_width: 2.0,
            fill: Some(Color::from_rgb8(1, 2, 3)),
        };
        let object = document.new_object(Shape::Path(path), style);
        let placements = document.append_placements(vec![object.into()]);
        for placement in &placements {
            document.insert_placement(placement);
        }
        let svg = to_svg(&document);
        assert!(svg.contains("stroke=\"none\""), "{svg}");
        assert_eq!(styles_of(&svg), vec![style]);
    }
}
