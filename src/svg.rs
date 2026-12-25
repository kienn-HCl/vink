//! ドキュメントの SVG 入出力 (仕様書 §4.4 の `:w` と `:e`)。
//!
//! 書き出しは自前。パスの `d` 属性は kurbo の [`BezPath::to_svg`] がそのまま出すので、
//! ここが組み立てるのは外側の要素だけで済む。
//!
//! 読み込みも自前。当初は usvg を使っていたが、usvg は `<rect>` や `<circle>` を
//! すべてパスへ均すため、vink が図形として書き出したものを開き直すとパスへ降格して
//! しまう。図形のまま往復させるには自前で読むしかない (§9)。

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io;
use std::path::Path;
use std::sync::Arc;

use kurbo::{Affine, BezPath, Ellipse, Point, Rect, Size, Vec2};
use peniko::Color;

use crate::document::{
    DEFAULT_CANVAS, Document, Group, Image, Node, Object, Rigid, Shape, Style, Text,
};
use crate::image::ImageData;
use crate::text::BUNDLED_FAMILY;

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
    // ロックしたレイヤーがあるときだけ、ロックの印 (`sodipodi:insensitive`) の名前空間を宣言する。
    let sodipodi = if document.layers().any(|layer| layer.locked) {
        format!(" xmlns:sodipodi=\"{SODIPODI_NS}\"")
    } else {
        String::new()
    };
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\"{sodipodi} width=\"{width}\" \
         height=\"{height}\" viewBox=\"0 0 {width} {height}\">"
    );
    if let Some(background) = &document.background {
        let _ = write_image(&mut out, "  ", background, BACKGROUND_ATTRS);
    }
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
    // 隠したレイヤーは `display="none"`、ロックしたレイヤーは Inkscape と同じ
    // `sodipodi:insensitive="true"` で残す (§4.4)。
    let hidden = if group.hidden {
        " display=\"none\""
    } else {
        ""
    };
    let locked = if group.locked {
        " sodipodi:insensitive=\"true\""
    } else {
        ""
    };
    let _ = writeln!(
        out,
        "{indent}<g{id}{}{hidden}{locked}>",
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
        Shape::Image(image) => write_image(out, &indent, image, ""),
        Shape::Text(text) => write_text(out, &indent, text, &style),
    };
}

/// 文字を `<text>` として書く (M13)。
///
/// 置き場所は画像と同じく、平行移動だけなら `x` `y`、それ以外は `transform="matrix(...)"`。
/// `font-family` には選んだ名前のあとに同梱の名前を並べる。読む側にそのフォントが無くても
/// 同梱と同じ字形に寄るように。空白をそのまま残すため `xml:space="preserve"` を付ける。
///
/// 改行のある文字は、行ごとに `<tspan>` にして `x` `y` で行の頭を置く。`y` は vink が並べた
/// ベースラインの位置で、ほかのソフトで開いても同じ行送りになる。
fn write_text(out: &mut String, indent: &str, text: &Text, style: &str) -> std::fmt::Result {
    let [a, b, c, d, e, f] = text.affine.as_coeffs();
    // 行の頭を置く位置 (要素の座標)。平行移動だけなら x y に入れ、それ以外は原点。
    let (placement, (x, y)) = if (a, b, c, d) == (1.0, 0.0, 0.0, 1.0) {
        (format!(" x=\"{}\" y=\"{}\"", number(e), number(f)), (e, f))
    } else {
        (
            format!(
                " transform=\"matrix({})\"",
                [a, b, c, d, e, f].map(number).join(" ")
            ),
            (0.0, 0.0),
        )
    };
    let body = if text.content.contains('\n') {
        let baselines = &text.layout().baselines;
        text.content
            .split('\n')
            .enumerate()
            .map(|(i, line)| {
                let baseline = baselines
                    .get(i)
                    .copied()
                    .unwrap_or(i as f64 * text.size * 1.25);
                format!(
                    "<tspan x=\"{}\" y=\"{}\">{}</tspan>",
                    number(x),
                    number(y + baseline),
                    escape(line)
                )
            })
            .collect()
    } else {
        escape(&text.content)
    };
    let quoted = |name: &str| format!("&apos;{}&apos;", escape(name));
    let mut families = quoted(&text.family);
    if text.family != BUNDLED_FAMILY {
        families.push_str(", ");
        families.push_str(&quoted(BUNDLED_FAMILY));
    }
    writeln!(
        out,
        "{indent}<text{placement} font-family=\"{families}\" font-size=\"{}\" \
         xml:space=\"preserve\" {style}>{body}</text>",
        number(text.size),
    )
}

/// 画像を `<image>` として書く (M12)。画素は data URI で埋め込む (§9)。
///
/// 幅と高さは画素の数のままにし、配置は `transform` が持つ。平行移動だけなら `x` `y` で、
/// それ以外は `matrix(...)` で出す。参照先の属性は SVG 2 の `href` で書く。スタイルは
/// 画像に効かないので書かない。
///
/// `extra` は `<image` の直後に足す属性 (先頭に空白を含める)。下敷きの印に使う。
fn write_image(out: &mut String, indent: &str, image: &Image, extra: &str) -> std::fmt::Result {
    let size = image.data.size();
    let [a, b, c, d, e, f] = image.affine.as_coeffs();
    let placement = if (a, b, c, d) == (1.0, 0.0, 0.0, 1.0) {
        let mut attrs = String::new();
        if e != 0.0 {
            let _ = write!(attrs, " x=\"{}\"", number(e));
        }
        if f != 0.0 {
            let _ = write!(attrs, " y=\"{}\"", number(f));
        }
        attrs
    } else {
        format!(
            " transform=\"matrix({})\"",
            [a, b, c, d, e, f].map(number).join(" ")
        )
    };
    writeln!(
        out,
        "{indent}<image{extra}{placement} width=\"{}\" height=\"{}\" href=\"{}\"/>",
        number(size.width),
        number(size.height),
        image.data.to_data_uri()
    )
}

/// トレース用の下敷き (§4.4 の `:background`) に付ける属性。
///
/// `<svg>` 直下でこの印を持つ `<image>` だけを下敷きとして読み戻す。`opacity` は他のツールで
/// 開いたときも vink と同じく薄く見せるためのもので、読むときは見ない。
const BACKGROUND_ATTRS: &str = " data-vink=\"background\" opacity=\"0.5\"";

/// SVG 文書としてファイルに書き出す。
pub fn write_file(document: &Document, path: &Path) -> io::Result<()> {
    crate::safe_write::write(path, to_svg(document).as_bytes())
}

/// SVG ファイルを読み込む (§4.4 の `:e`)。
///
/// `<image>` がファイルを参照していれば、相対パスは SVG ファイルのあるディレクトリから引く。
/// 読めなかった要素の数も返し、`:e` の知らせに出す (§3.5)。
pub fn read_file(path: &Path) -> Result<ReadSvg, ReadError> {
    let text = std::fs::read_to_string(path).map_err(ReadError::Io)?;
    read_svg(&text, path.parent())
}

/// 読み込んだドキュメントと、読めずに飛ばした要素の数 (§3.5)。
#[derive(Debug)]
pub struct ReadSvg {
    pub document: Document,
    pub skipped: usize,
}

/// SVG 文書からドキュメントを組み立てる。
///
/// 読み込みは自前で書いている。usvg は `<rect>` や `<circle>` をすべてパスへ均すので、
/// 図形として保存したものが開き直したときにパスへ降格してしまうため (§9)。
/// 代わりに扱えるのは素直な SVG に限られる。CSS や `use` の展開には対応しない。
///
/// `<svg>` 直下の `<g>` がレイヤー、その中の `<g>` がグループになる。`transform` は
/// 剛体の部分をグループに持たせ、残り (拡大縮小・せん断) は子の座標へ焼き込む (§9)。
/// `viewBox` からキャンバスへの変換も同じ仕組みで焼き込む。`<svg>` 直下の `<g>` の外に
/// 並ぶ図形は、続くものどうしを1枚のレイヤーにまとめて出てきた順の位置に置く。
/// 線と塗りの属性は `<g>` から子へ継承する。
#[cfg(test)]
pub fn from_svg(text: &str) -> Result<Document, ReadError> {
    read_svg(text, None).map(|read| read.document)
}

/// [`from_svg`] の本体。`base` は `<image>` の相対パスを引く起点 (無ければカレント)。
fn read_svg(text: &str, base: Option<&Path>) -> Result<ReadSvg, ReadError> {
    let xml = roxmltree::Document::parse(text).map_err(ReadError::Parse)?;
    let root = xml.root_element();
    if !root.has_tag_name("svg") {
        return Err(ReadError::NotSvg);
    }

    let (canvas, view_box) = canvas_and_transform(root);
    let mut document = Document::default();
    document.canvas = canvas;

    // `<svg>` に書いた線と塗りも子へ継承する。何も書いていなければ SVG の初期値
    // (塗りは黒、線は無し、線の太さは 1) から始める。vink の新しく描くものの既定
    // (ペン) を当てると、他のツールで作ったファイルの見た目が変わってしまう (§9)。
    let base_style = parse_style(root, &SVG_INITIAL_STYLE);
    // レイヤーに付ける名前は、ファイルにある直下の `<g id>` (後ろに出てくるものも含む) と
    // ぶつからないようにする。vink が付ける名前は `layerN` なので、それだけを避ければよい。
    let mut used_names: HashSet<String> = root
        .children()
        .filter(roxmltree::Node::is_element)
        .filter(|node| is_svg_element(*node) && node.has_tag_name("g"))
        .filter_map(|node| {
            node.attribute("id")
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .collect();
    let mut next_layer = 0usize;
    let mut fresh_layer_name = |used: &mut HashSet<String>| loop {
        let name = format!("layer{next_layer}");
        next_layer += 1;
        if used.insert(name.clone()) {
            return name;
        }
    };

    let mut skipped = 0usize;
    let mut layers: Vec<Group> = Vec::new();
    // レイヤーの外に続く図形を入れるレイヤーの位置。`<g>` が来たら区切る。
    let mut run: Option<usize> = None;
    for node in root.children().filter(roxmltree::Node::is_element) {
        if !is_svg_element(node) {
            continue;
        }
        if node.has_tag_name("image") && node.attribute("data-vink") == Some("background") {
            // 下敷きは木に入れない。2つ以上あれば最後のものを使う。
            if let Some(Shape::Image(image)) = parse_image(node, base) {
                let transform = parse_transform(node.attribute("transform"));
                document.background = Some(Image {
                    affine: view_box * transform * image.affine,
                    data: image.data,
                });
            } else {
                skipped += 1;
            }
        } else if node.has_tag_name("g") {
            let name = node
                .attribute("id")
                .filter(|id| !id.is_empty())
                .map_or_else(|| fresh_layer_name(&mut used_names), str::to_owned);
            let mut layer = document.new_layer(name);
            let (rigid, rest) =
                Rigid::split(view_box * parse_transform(node.attribute("transform")));
            layer.transform = rigid;
            let style = parse_style(node, &base_style);
            layer.children = read_children(node, &mut document, &style, rest, base, &mut skipped);
            layer.hidden = is_display_none(node);
            layer.locked = node.attribute((SODIPODI_NS, "insensitive")) == Some("true");
            layers.push(layer);
            run = None;
        } else if let Some(read) = read_node(
            node,
            &mut document,
            &base_style,
            view_box,
            base,
            &mut skipped,
        ) {
            // レイヤーの外の図形は、続くものどうしを1枚のレイヤーにまとめる。
            let index = match run {
                Some(index) => index,
                None => {
                    let name = fresh_layer_name(&mut used_names);
                    layers.push(document.new_layer(name));
                    let index = layers.len() - 1;
                    run = Some(index);
                    index
                }
            };
            layers[index].push(read);
        }
    }
    document.replace_layers(layers);
    Ok(ReadSvg { document, skipped })
}

/// キャンバスの大きさと、`viewBox` からキャンバスへの変換を求める (§3.5)。
///
/// `width` `height` の片方だけ読めたら、もう片方は `viewBox` の縦横比から補う。両方読めず
/// `viewBox` があればその大きさを使う。`viewBox` も無ければ、読めた方だけ使い、残りは
/// 既定のキャンバスの値にする。
fn canvas_and_transform(root: roxmltree::Node) -> (Size, Affine) {
    let width = root.attribute("width").and_then(parse_length);
    let height = root.attribute("height").and_then(parse_length);
    let view_box = root.attribute("viewBox").and_then(parse_view_box);
    let canvas = match (width, height, view_box) {
        (Some(width), Some(height), _) => Size::new(width, height),
        (Some(width), None, Some(vb)) => Size::new(width, width * vb.height() / vb.width()),
        (None, Some(height), Some(vb)) => Size::new(height * vb.width() / vb.height(), height),
        (None, None, Some(vb)) => vb.size(),
        (Some(width), None, None) => Size::new(width, DEFAULT_CANVAS.height),
        (None, Some(height), None) => Size::new(DEFAULT_CANVAS.width, height),
        (None, None, None) => DEFAULT_CANVAS,
    };
    let transform = view_box.map_or(Affine::IDENTITY, |vb| view_box_transform(root, vb, canvas));
    (canvas, transform)
}

/// `viewBox` の範囲をキャンバスへ写す変換 (§3.5)。
///
/// 既定は縦横比を保って収め中央に置く。`preserveAspectRatio="none"` なら引き伸ばす
/// (画像の読み込みと同じ割り切り)。
fn view_box_transform(root: roxmltree::Node, view_box: Rect, canvas: Size) -> Affine {
    let sx = canvas.width / view_box.width();
    let sy = canvas.height / view_box.height();
    let stretch = root
        .attribute("preserveAspectRatio")
        .is_some_and(|value| value.trim() == "none");
    let to_origin = Affine::translate((-view_box.x0, -view_box.y0));
    let affine = if stretch {
        Affine::scale_non_uniform(sx, sy) * to_origin
    } else {
        let scale = sx.min(sy);
        let offset = Vec2::new(
            (canvas.width - view_box.width() * scale) / 2.0,
            (canvas.height - view_box.height() * scale) / 2.0,
        );
        Affine::translate(offset) * Affine::scale(scale) * to_origin
    };
    // 恒等変換のとき、原点のずれや中央寄せの計算で残った誤差をレイヤーへ持ち込まない。
    let snapped = Affine::new(affine.as_coeffs().map(|value| {
        if value.abs() < 1e-12 {
            0.0
        } else if (value - 1.0).abs() < 1e-12 {
            1.0
        } else {
            value
        }
    }));
    if snapped.as_coeffs() == Affine::IDENTITY.as_coeffs() {
        Affine::IDENTITY
    } else {
        snapped
    }
}

/// SVG の名前空間 (または名前空間なし) の要素か。Inkscape のメタデータなどは絵ではない。
fn is_svg_element(node: roxmltree::Node) -> bool {
    matches!(node.tag_name().namespace(), None | Some(SVG_NS))
}

/// 子要素か空白でない文字を持つか。空の `<defs>` `<style>` `<g>` を見分けるのに使う。
fn has_content(node: roxmltree::Node) -> bool {
    node.children().any(|child| {
        child.is_element()
            || (child.is_text() && child.text().is_some_and(|text| !text.trim().is_empty()))
    })
}

/// SVG の名前空間。
const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// Inkscape がロックの印 (`sodipodi:insensitive`) に使う名前空間。
const SODIPODI_NS: &str = "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd";

/// `display="none"` か、`style` の `display:none` で隠してあるか。
fn is_display_none(node: roxmltree::Node) -> bool {
    style_declarations(node)
        .iter()
        .rev()
        .find(|(key, _)| *key == "display")
        .map(|(_, value)| *value)
        .or_else(|| node.attribute("display"))
        .is_some_and(|value| value.trim() == "none")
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
    base: Option<&Path>,
    skipped: &mut usize,
) -> Vec<Node> {
    parent
        .children()
        .filter(roxmltree::Node::is_element)
        .filter_map(|node| read_node(node, document, inherited, bake, base, skipped))
        .collect()
}

/// 要素1つを読む。読めない要素は飛ばして `skipped` に数える (§3.5)。
///
/// `<title>` `<desc>` `<metadata>`、空の `<defs>` `<style>` `<g>`、SVG 以外の名前空間の
/// 要素は数えない。中身のある `<defs>` `<style>` はそれ自体を1と数え、読める子を1つも
/// 含まない `<g>` は中で飛ばした要素だけを数える。
///
/// 図形の `transform` は形へ焼き込む。拡大縮小が入っていれば線幅も同じ割合で太らせ、
/// 他のツールでの見た目を保つ (vink のグループは拡大縮小を持てないので、焼き込むと
/// 線幅だけが元のままになるため / §9)。
fn read_node(
    node: roxmltree::Node,
    document: &mut Document,
    inherited: &Style,
    bake: Affine,
    base: Option<&Path>,
    skipped: &mut usize,
) -> Option<Node> {
    if !is_svg_element(node) {
        return None;
    }
    match node.tag_name().name() {
        "title" | "desc" | "metadata" => return None,
        "defs" | "style" => {
            if has_content(node) {
                *skipped += 1;
            }
            return None;
        }
        _ => {}
    }
    let mut style = parse_style(node, inherited);
    let affine = bake * parse_transform(node.attribute("transform"));
    if node.has_tag_name("g") {
        let (rigid, rest) = Rigid::split(affine);
        let mut group = document.new_group(rigid);
        group.name = node
            .attribute("id")
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        group.children = read_children(node, document, &style, rest, base, skipped);
        return (!group.children.is_empty()).then_some(Node::Group(group));
    }
    let parsed = if node.has_tag_name("image") {
        parse_image(node, base)
    } else if node.has_tag_name("text") {
        parse_text(node)
    } else {
        parse_shape(node)
    };
    let Some(mut shape) = parsed else {
        *skipped += 1;
        return None;
    };
    if affine != Affine::IDENTITY {
        // 文字は変換を自分で持ち、線も一緒に拡大されるので、線幅は太らせない。
        let scales_stroke = !matches!(shape, Shape::Text(_));
        shape = shape.transformed(affine);
        let factor = affine.determinant().abs().sqrt();
        if scales_stroke && (factor - 1.0).abs() > 1e-9 {
            style.stroke_width *= factor;
        }
    }
    Some(Node::Object(document.new_object(shape, style)))
}

/// 要素から図形を読む。
fn parse_shape(node: roxmltree::Node) -> Option<Shape> {
    let attr = |name: &str| node.attribute(name).and_then(parse_px);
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
        _ => None,
    }
}

/// `<text>` を読む (M13)。
///
/// `y` か `dy` を持つ子の `<tspan>` は次の行の始まりとして読み、改行でつなぐ (行送りは
/// vink のものに揃える)。ほかの `<tspan>` はその行に続ける。`xml:space="preserve"` が
/// 無ければ SVG の既定どおり、行の中の改行を捨て、続く空白を1つにまとめ、両端の空白を落とす。
/// 置き場所は要素の `x` `y` (並びなら先頭)。要素に無ければ先頭の `<tspan>` のもの。`font-family` と `font-size` は要素か祖先の
/// 指定を使い、無ければ同梱のフォントと 16 (SVG の既定) にする。`font-family` の並びは
/// 先頭の名前だけを持ち、`sans-serif` のような総称は同梱のフォントとして読む。
fn parse_text(node: roxmltree::Node) -> Option<Shape> {
    let texts = |n: roxmltree::Node| -> String {
        n.descendants()
            .filter(roxmltree::Node::is_text)
            .filter_map(|t| t.text())
            .collect()
    };
    let mut lines = vec![String::new()];
    let mut started = false;
    for child in node.children() {
        // `<tspan>` のあいだの改行と字下げは書式のためのもので、字ではない。
        if child.is_text()
            && child
                .text()
                .is_some_and(|t| t.contains('\n') && t.trim().is_empty())
        {
            continue;
        }
        if child.has_tag_name("tspan") {
            let new_line = child.attribute("y").is_some() || child.attribute("dy").is_some();
            if new_line && started {
                lines.push(String::new());
            }
            started = true;
        } else if child.is_text() && child.text().is_some_and(|t| !t.trim().is_empty()) {
            started = true;
        }
        if let Some(line) = lines.last_mut() {
            line.push_str(&texts(child));
        }
    }
    let preserve = node
        .ancestors()
        .find_map(|n| n.attribute(("http://www.w3.org/XML/1998/namespace", "space")))
        == Some("preserve");
    let content = lines
        .iter()
        .map(|raw| {
            if preserve {
                raw.replace(['\n', '\r'], "").replace('\t', " ")
            } else {
                raw.split_whitespace().collect::<Vec<_>>().join(" ")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let first_tspan = node.children().find(|c| c.has_tag_name("tspan"));
    let first_number = |name: &str| {
        node.attribute(name)
            .or_else(|| first_tspan.and_then(|t| t.attribute(name)))
            .and_then(|v| v.split([' ', ',']).find(|p| !p.is_empty()))
            .and_then(parse_px)
            .unwrap_or(0.0)
    };
    let origin = Point::new(first_number("x"), first_number("y"));
    let size = inherited_value(node, "font-size")
        .and_then(parse_length)
        .unwrap_or(16.0);
    let family = inherited_value(node, "font-family")
        .and_then(first_family)
        .unwrap_or_else(|| BUNDLED_FAMILY.to_owned());
    Some(Shape::Text(Text::at(origin, content, family, size)))
}

/// 要素か、いちばん近い祖先に書かれた指定の値。`style` 属性を属性より優先する。
fn inherited_value<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.ancestors()
        .filter(roxmltree::Node::is_element)
        .find_map(|n| {
            style_declarations(n)
                .into_iter()
                .rev()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value)
                .or_else(|| n.attribute(name))
        })
}

/// `font-family` の並びの先頭の名前。総称 (`sans-serif` など) なら同梱のフォント。
fn first_family(list: &str) -> Option<String> {
    let first = list
        .split(',')
        .next()?
        .trim()
        .trim_matches(['\'', '"'])
        .trim();
    if first.is_empty() {
        return None;
    }
    const GENERIC: &[&str] = &[
        "serif",
        "sans-serif",
        "monospace",
        "cursive",
        "fantasy",
        "system-ui",
    ];
    if GENERIC.contains(&first) {
        return Some(BUNDLED_FAMILY.to_owned());
    }
    Some(first.to_owned())
}

/// `<image>` を読む (M12)。読めなければ `None` (要素ごと飛ばす)。
///
/// 参照先は `href` と、SVG 1.1 の `xlink:href` の両方を見る。data URI ならそれを、そうで
/// なければファイルのパスとして `base` から引く (http などは読まない)。読んだ画像は
/// 書き出すときに埋め込む。
///
/// `x` `y` `width` `height` の枠へ、`preserveAspectRatio` に従って収める。`none` なら枠いっぱい
/// に引き伸ばし、それ以外は縦横比を保って枠の中央に収める (SVG の既定の `xMidYMid meet`)。
/// 寄せる位置と `slice` の違いは扱わない。幅か高さが無ければ画素の数を使う。
fn parse_image(node: roxmltree::Node, base: Option<&Path>) -> Option<Shape> {
    const XLINK: &str = "http://www.w3.org/1999/xlink";
    let href = node
        .attribute("href")
        .or_else(|| node.attribute((XLINK, "href")))?
        .trim();
    let data = if href.starts_with("data:") {
        ImageData::from_data_uri(href).ok()?
    } else {
        if href.contains("://") && !href.starts_with("file://") {
            return None;
        }
        let path = Path::new(href.strip_prefix("file://").unwrap_or(href));
        let path = match base {
            Some(base) if path.is_relative() => base.join(path),
            _ => path.to_path_buf(),
        };
        ImageData::read_file(&path).ok()?
    };
    // 位置は負でもよいが、大きさは正のものだけ読む (0 以下は描かれない)。
    let position = |name: &str| node.attribute(name).and_then(parse_px).unwrap_or(0.0);
    let pixels = data.size();
    let (x, y) = (position("x"), position("y"));
    let width = match node.attribute("width") {
        Some(value) => parse_length(value)?,
        None => pixels.width,
    };
    let height = match node.attribute("height") {
        Some(value) => parse_length(value)?,
        None => pixels.height,
    };
    let (sx, sy) = (width / pixels.width, height / pixels.height);
    let stretch = node
        .attribute("preserveAspectRatio")
        .is_some_and(|value| value.trim() == "none");
    let fit = if stretch {
        Affine::translate((x, y)) * Affine::scale_non_uniform(sx, sy)
    } else {
        let scale = sx.min(sy);
        let offset = Vec2::new(
            (width - pixels.width * scale) / 2.0,
            (height - pixels.height * scale) / 2.0,
        );
        Affine::translate(Vec2::new(x, y) + offset) * Affine::scale(scale)
    };
    Some(Shape::Image(Image {
        affine: fit,
        data: Arc::new(data),
    }))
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

/// `width="210mm"` のような長さを px に直して読む (§3.5)。
///
/// 単位なしは px として扱い、`pt` `pc` `mm` `cm` `in` は 96dpi で換算する。`%` `em` `ex`
/// などは基準の長さが無いので読めないものとする。0 や負の値もそのまま返す。
fn parse_px(text: &str) -> Option<f64> {
    use svgtypes::{Length, LengthUnit};
    let length: Length = text.trim().parse().ok()?;
    let factor = match length.unit {
        LengthUnit::None | LengthUnit::Px => 1.0,
        LengthUnit::In => 96.0,
        LengthUnit::Cm => 96.0 / 2.54,
        LengthUnit::Mm => 96.0 / 25.4,
        LengthUnit::Pt => 96.0 / 72.0,
        LengthUnit::Pc => 96.0 / 6.0,
        LengthUnit::Em | LengthUnit::Ex | LengthUnit::Percent => return None,
    };
    Some(length.number * factor)
}

/// `width="800"` や線の太さのような、正の値だけを読む長さ。
fn parse_length(text: &str) -> Option<f64> {
    parse_px(text).filter(|v| *v > 0.0)
}

/// `viewBox="0 0 800 600"` から範囲 (原点と大きさ) を読む。
fn parse_view_box(text: &str) -> Option<Rect> {
    let values: Vec<f64> = text
        .split([' ', ','])
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect();
    match values.as_slice() {
        [x, y, width, height] if *width > 0.0 && *height > 0.0 => {
            Some(Rect::new(*x, *y, *x + *width, *y + *height))
        }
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

    #[test]
    fn 長さの単位を96dpiでpxに直す() {
        let close = |got: Option<f64>, want: f64| {
            assert!(
                got.is_some_and(|v| (v - want).abs() < 1e-9),
                "{got:?} != {want}"
            );
        };
        close(parse_px("12"), 12.0);
        close(parse_px("12px"), 12.0);
        close(parse_px("1in"), 96.0);
        close(parse_px("2.54cm"), 96.0);
        close(parse_px("25.4mm"), 96.0);
        close(parse_px("72pt"), 96.0);
        close(parse_px("6pc"), 96.0);
        close(parse_px("-5mm"), -5.0 * 96.0 / 25.4);
        for unreadable in ["50%", "2em", "2ex", "1rem"] {
            assert_eq!(parse_px(unreadable), None, "{unreadable}");
        }
        assert_eq!(parse_length("0"), None, "正の値だけ読む");
        assert_eq!(parse_length("-1"), None, "正の値だけ読む");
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
    fn 図形と画像と文字の位置も単位を読む() {
        let uri = png_data_uri(4, 3);
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300">
                 <rect x="25.4mm" y="1in" width="6pc" height="72pt" stroke="#000000"/>
                 <image x="25.4mm" y="72pt" width="4" height="3" href="{uri}"/>
                 <text x="1in" y="72pt">a</text>
               </svg>"##
        );
        let document = from_svg(&svg).unwrap();
        assert_eq!(
            document.nth_leaf(0).unwrap().shape.bounding_box(),
            Rect::new(96.0, 96.0, 192.0, 192.0)
        );
        assert_eq!(
            document.nth_leaf(1).unwrap().shape.bounding_box(),
            Rect::new(96.0, 96.0, 100.0, 99.0)
        );
        let Shape::Text(text) = &document.nth_leaf(2).unwrap().shape else {
            panic!("文字のはず");
        };
        assert_eq!(text.affine, Affine::translate((96.0, 96.0)));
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

    fn only_text(document: &Document) -> Text {
        match &document.nth_leaf(0).expect("葉がある").shape {
            Shape::Text(text) => text.clone(),
            other => panic!("文字のはず: {other:?}"),
        }
    }

    #[test]
    fn 文字は往復しても中身とフォントと置き方が保たれる() {
        let mut source = Document::default();
        let mut text = Text::at(
            Point::new(40.0, 80.0),
            "a < b & 日本語".to_owned(),
            "DejaVu Serif".to_owned(),
            20.0,
        );
        let plain = source.new_object(Shape::Text(text.clone()), Style::default());
        text.affine = Affine::rotate(0.5).then_translate(Vec2::new(100.0, 50.0));
        let turned = source.new_object(Shape::Text(text.clone()), Style::default());
        let mut layer = source.new_layer("layer0");
        layer.push(plain);
        layer.push(turned);
        source.replace_layers(vec![layer]);

        let svg = to_svg(&source);
        assert!(
            svg.contains("font-family=\"&apos;DejaVu Serif&apos;, &apos;Noto Sans JP&apos;\""),
            "選んだフォントの次に同梱のフォントを並べる: {svg}"
        );
        assert!(svg.contains(" x=\"40\" y=\"80\""), "{svg}");
        let document = from_svg(&svg).expect("読み込めるはず");
        assert_eq!(document.leaf_count(), 2);
        let read = only_text(&document);
        assert_eq!(read.content, "a < b & 日本語");
        assert_eq!(read.family, "DejaVu Serif");
        assert_eq!(read.size, 20.0);
        assert_eq!(read.affine, Affine::translate((40.0, 80.0)));
        let Shape::Text(read) = &document.nth_leaf(1).unwrap().shape else {
            panic!("文字のはず");
        };
        for (a, b) in read.affine.as_coeffs().iter().zip(text.affine.as_coeffs()) {
            assert!(
                (a - b).abs() < 1e-5,
                "数は6桁に丸めて書く: {:?}",
                read.affine
            );
        }
    }

    #[test]
    fn 改行のある文字は行ごとのtspanで往復する() {
        let mut source = Document::default();
        let mut text = Text::at(
            Point::new(40.0, 80.0),
            "一行目\n\n  三行目 ".to_owned(),
            BUNDLED_FAMILY.to_owned(),
            20.0,
        );
        let plain = source.new_object(Shape::Text(text.clone()), Style::default());
        text.affine = Affine::rotate(0.5).then_translate(Vec2::new(100.0, 50.0));
        let turned = source.new_object(Shape::Text(text.clone()), Style::default());
        let mut layer = source.new_layer("layer0");
        layer.push(plain);
        layer.push(turned);
        source.replace_layers(vec![layer]);

        let svg = to_svg(&source);
        let baselines = text.layout().baselines.clone();
        assert_eq!(baselines.len(), 3, "{baselines:?}");
        assert!(
            svg.contains(&format!(
                "<tspan x=\"40\" y=\"{}\"></tspan>",
                number(80.0 + baselines[1])
            )),
            "空の行も行として書く: {svg}"
        );
        assert!(
            svg.contains("<tspan x=\"0\" y=\"0\">一行目</tspan>"),
            "{svg}"
        );

        let document = from_svg(&svg).expect("読み込めるはず");
        let read = only_text(&document);
        assert_eq!(read.content, "一行目\n\n  三行目 ");
        assert_eq!(read.affine, Affine::translate((40.0, 80.0)));
        let Shape::Text(read) = &document.nth_leaf(1).unwrap().shape else {
            panic!("文字のはず");
        };
        assert_eq!(read.content, "一行目\n\n  三行目 ");
    }

    #[test]
    fn ほかのツールの複数行の文字を読む() {
        // Inkscape 風: 行ごとの tspan が y か dy を持ち、あいだに改行と字下げがある。
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <text xml:space="preserve" style="font-size:10px">
               <tspan x="10" y="20">first</tspan>
               <tspan x="10" dy="12">second <tspan>part</tspan></tspan>
             </text>
           </svg>"##;
        let document = from_svg(svg).expect("読み込めるはず");
        let read = only_text(&document);
        assert_eq!(read.content, "first\nsecond part");
        assert_eq!(read.affine, Affine::translate((10.0, 20.0)));
    }

    #[test]
    fn 同梱のフォントだけなら並べない() {
        let mut source = Document::default();
        let text = Text::at(Point::ZERO, "x".to_owned(), BUNDLED_FAMILY.to_owned(), 16.0);
        let object = source.new_object(Shape::Text(text), Style::default());
        let mut layer = source.new_layer("layer0");
        layer.push(object);
        source.replace_layers(vec![layer]);
        assert!(to_svg(&source).contains("font-family=\"&apos;Noto Sans JP&apos;\""));
    }

    #[test]
    fn ほかのツールの文字を読む() {
        // Inkscape 風: スタイルは style 属性に、本文は tspan に、大きさはグループから継承する。
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g style="font-size:12px">
               <text x="10 20 30" y="40" style="font-family:'Source Han Sans', sans-serif;fill:#ff0000">
                 <tspan>Hello</tspan>
                 <tspan>  world</tspan>
               </text>
               <text x="0" y="0" font-family="serif" font-size="30">x</text>
             </g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert_eq!(document.leaf_count(), 2);
        let first = only_text(&document);
        assert_eq!(
            first.content, "Hello world",
            "空白は詰め、tspan は1行につなぐ"
        );
        assert_eq!(first.family, "Source Han Sans");
        assert_eq!(first.size, 12.0);
        assert_eq!(
            first.affine,
            Affine::translate((10.0, 40.0)),
            "x は先頭の値"
        );
        assert_eq!(
            document.nth_leaf(0).unwrap().style.fill,
            Some(Color::from_rgb8(0xff, 0, 0))
        );
        let Shape::Text(second) = &document.nth_leaf(1).unwrap().shape else {
            panic!("文字のはず");
        };
        assert_eq!(second.family, BUNDLED_FAMILY, "総称のフォントは同梱で描く");
        assert_eq!(second.size, 30.0);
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
             <g id="layer0"><g><use href="#x"/></g><path d="M0,0 L10,0"/></g>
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

    /// 画像1つだけのドキュメント。
    fn document_with_image(affine: Affine, width: u16, height: u16) -> Document {
        let mut document = Document::default();
        let data = ImageData::decode(crate::image::tests::png(width, height)).unwrap();
        let shape = Shape::Image(Image {
            affine,
            data: Arc::new(data),
        });
        let object = document.new_object(shape, Style::default());
        for placement in document.append_placements(vec![object.into()]) {
            document.insert_placement(&placement);
        }
        document
    }

    fn only_image(document: &Document) -> Image {
        match &document.nth_leaf(0).expect("画像が1つある").shape {
            Shape::Image(image) => image.clone(),
            other => panic!("画像のはず: {other:?}"),
        }
    }

    #[test]
    fn 画像は元のバイト列ごと埋め込んで往復する() {
        let source = document_with_image(Affine::translate((40.0, 24.0)), 4, 3);
        let svg = to_svg(&source);
        assert!(
            svg.contains(
                r#"<image x="40" y="24" width="4" height="3" href="data:image/png;base64,"#
            ),
            "{svg}"
        );
        // 画像はスタイルを持たない (§9)。
        let line = svg.lines().find(|line| line.contains("<image")).unwrap();
        assert!(!line.contains("fill") && !line.contains("stroke"), "{line}");

        let image = only_image(&from_svg(&svg).unwrap());
        assert_eq!(image.affine, Affine::translate((40.0, 24.0)));
        assert_eq!(image.data, only_image(&source).data, "バイト列が変わらない");
    }

    #[test]
    fn 回した画像は行列で往復する() {
        let affine = Affine::translate((100.0, 50.0)) * Affine::rotate(0.5) * Affine::scale(2.0);
        let source = document_with_image(affine, 4, 3);
        let svg = to_svg(&source);
        assert!(svg.contains("transform=\"matrix("), "{svg}");

        let read = only_image(&from_svg(&svg).unwrap()).affine.as_coeffs();
        for (got, want) in read.iter().zip(affine.as_coeffs()) {
            assert!((got - want).abs() < 1e-6, "{read:?} != {affine:?}");
        }
    }

    #[test]
    fn 鏡像の画像も向きを保つ() {
        // 矩形と違い、裏返しや半回転を畳まない。画像は向きで見た目が変わる。
        let affine = Affine::translate((10.0, 10.0)) * Affine::FLIP_X;
        let source = document_with_image(affine, 4, 3);
        let read = only_image(&from_svg(&to_svg(&source)).unwrap()).affine;
        assert_eq!(read, affine);
    }

    #[test]
    fn 下敷きは印付きでsvg直下の先頭に書き下敷きとして読み戻す() {
        let mut source = document_with_image(Affine::translate((40.0, 24.0)), 4, 3);
        let data = ImageData::decode(crate::image::tests::png(8, 6)).unwrap();
        let affine = Affine::translate((0.0, 50.0)) * Affine::scale(100.0);
        source.background = Some(Image {
            affine,
            data: Arc::new(data),
        });
        let svg = to_svg(&source);
        let first = svg.lines().nth(2).expect("<svg> の次の行");
        assert!(
            first
                .starts_with(r#"  <image data-vink="background" opacity="0.5" transform="matrix("#),
            "図形より下に描かれるよう先頭に置く: {svg}"
        );

        let read = from_svg(&svg).unwrap();
        let background = read.background.clone().expect("下敷きとして読む");
        assert_eq!(background.affine, affine);
        assert_eq!(background.data, source.background.unwrap().data);
        assert_eq!(read.leaf_count(), 1, "下敷きは図形に数えない");
        assert_eq!(only_image(&read).affine, Affine::translate((40.0, 24.0)));
    }

    #[test]
    fn 印の無いsvg直下の画像は図形として読む() {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <image opacity="0.5" width="4" height="3" href="{}"/>
               </svg>"#,
            png_data_uri(4, 3)
        );
        let read = from_svg(&svg).unwrap();
        assert!(read.background.is_none());
        assert_eq!(read.leaf_count(), 1);
    }

    fn png_data_uri(width: u16, height: u16) -> String {
        ImageData::decode(crate::image::tests::png(width, height))
            .unwrap()
            .to_data_uri()
    }

    #[test]
    fn xlink_hrefの画像も読む() {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
                 <image x="8" y="8" width="8" height="6" xlink:href="{}"/>
               </svg>"#,
            png_data_uri(4, 3)
        );
        let image = only_image(&from_svg(&svg).unwrap());
        assert_eq!(
            image.bounding_box(),
            Rect::new(8.0, 8.0, 16.0, 14.0),
            "画素の 2 倍の大きさで置かれる"
        );
    }

    #[test]
    fn 縦横比が違えば中央に収め_noneなら引き伸ばす() {
        let uri = png_data_uri(4, 2);
        let read = |extra: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg">
                     <image width="40" height="40" {extra} href="{uri}"/>
                   </svg>"#
            );
            only_image(&from_svg(&svg).unwrap()).bounding_box()
        };
        assert_eq!(
            read(""),
            Rect::new(0.0, 10.0, 40.0, 30.0),
            "既定は収めて中央"
        );
        assert_eq!(
            read(r#"preserveAspectRatio="none""#),
            Rect::new(0.0, 0.0, 40.0, 40.0)
        );
    }

    #[test]
    fn 相対パスの画像はsvgの置き場所から引く() {
        let dir = std::env::temp_dir().join(format!("vink-image-ref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pic.png"), crate::image::tests::png(4, 3)).unwrap();
        let svg_path = dir.join("doc.svg");
        std::fs::write(
            &svg_path,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="pic.png"/></svg>"#,
        )
        .unwrap();

        let document = read_file(&svg_path).unwrap().document;
        assert_eq!(
            only_image(&document).bounding_box(),
            Rect::new(0.0, 0.0, 4.0, 3.0)
        );
        // 書き出すときは埋め込みになる。
        assert!(to_svg(&document).contains("href=\"data:image/png;base64,"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ネット上の画像や壊れた画像は読み飛ばす() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg">
                       <image href="https://example.com/a.png" width="4" height="4"/>
                       <image href="data:image/png;base64,AAAA" width="4" height="4"/>
                       <rect width="4" height="4"/>
                     </svg>"#;
        let document = from_svg(svg).unwrap();
        assert_eq!(document.leaf_count(), 1, "矩形だけが残る");
    }

    #[test]
    fn mmの大きさとviewboxの拡縮を図形と線幅に焼き込む() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm"
                          viewBox="0 0 210 297">
             <rect x="10" y="20" width="30" height="40" fill="none" stroke="#000000"
                   stroke-width="1"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let scale = 96.0 / 25.4;
        assert!((document.canvas.width - 210.0 * scale).abs() < 1e-9);
        assert!((document.canvas.height - 297.0 * scale).abs() < 1e-9);
        assert!(
            document.layers().next().unwrap().transform.is_identity(),
            "拡縮はレイヤーではなく図形へ焼き込む"
        );
        let leaf = document.leaves().next().unwrap();
        let bounds = leaf.bounding_box();
        for (got, want) in [
            (bounds.x0, 10.0 * scale),
            (bounds.y0, 20.0 * scale),
            (bounds.x1, 40.0 * scale),
            (bounds.y1, 60.0 * scale),
        ] {
            assert!((got - want).abs() < 1e-9, "{bounds:?}");
        }
        assert!((leaf.object.style.stroke_width - scale).abs() < 1e-9);
    }

    #[test]
    fn viewboxの原点のずれと拡縮が図形に効く() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"
                          viewBox="10 20 100 50">
             <rect x="10" y="20" width="10" height="5" fill="none" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        assert_eq!(document.canvas, Size::new(200.0, 100.0));
        let leaf = document.leaves().next().unwrap();
        assert_eq!(leaf.bounding_box(), Rect::new(0.0, 0.0, 20.0, 10.0));
    }

    #[test]
    fn 恒等のviewboxはレイヤーに余計な変換を付けない() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300"
                          viewBox="0 0 400 300">
             <g id="layer0"><rect x="8" y="16" width="40" height="20" stroke="#000000"/></g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let layer = document.layers().next().unwrap();
        assert!(layer.transform.is_identity(), "{:?}", layer.transform);
        assert!(document.leaves().next().unwrap().is_untransformed());
    }

    #[test]
    fn 縦横比が違えば中央に収め_noneなら引き伸ばす_viewbox() {
        let read = |extra: &str| {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"
                          viewBox="0 0 100 50" {extra}>
                     <rect x="0" y="0" width="10" height="5" fill="none" stroke="#000000"/>
                   </svg>"##
            );
            from_svg(&svg)
                .unwrap()
                .leaves()
                .next()
                .unwrap()
                .bounding_box()
        };
        assert_eq!(read(""), Rect::new(0.0, 50.0, 20.0, 60.0));
        assert_eq!(
            read(r#"preserveAspectRatio="none""#),
            Rect::new(0.0, 0.0, 20.0, 20.0)
        );
    }

    #[test]
    fn 片方だけの大きさや読めない大きさはviewboxから補う() {
        let canvas = |svg: &str| from_svg(svg).unwrap().canvas;
        // width だけなら viewBox の縦横比から高さを補う。
        assert_eq!(
            canvas(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="200"
                           viewBox="0 0 100 50"/>"##
            ),
            Size::new(200.0, 100.0)
        );
        // `%` は読めないので、両方読めないのと同じく viewBox の大きさになる。
        assert_eq!(
            canvas(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="100%" height="100%"
                           viewBox="0 0 100 50"/>"##
            ),
            Size::new(100.0, 50.0)
        );
        // viewBox だけなら、原点のずれを写してキャンバスは viewBox の大きさ。
        let document = from_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="10 20 100 50">
                 <rect x="10" y="20" width="10" height="5" stroke="#000000"/>
               </svg>"##,
        )
        .unwrap();
        assert_eq!(document.canvas, Size::new(100.0, 50.0));
        assert_eq!(
            document.leaves().next().unwrap().bounding_box(),
            Rect::new(0.0, 0.0, 10.0, 5.0)
        );
        // viewBox も無ければ、読めた方だけ使い、残りは既定のキャンバスの値。
        assert_eq!(
            canvas(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200"/>"#),
            Size::new(200.0, 600.0)
        );
    }

    #[test]
    fn viewboxとレイヤーの変換が重なっても葉と下敷きの位置が正しい() {
        let uri = png_data_uri(4, 2);
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"
                      viewBox="0 0 100 50">
                 <image data-vink="background" transform="translate(3 4)" width="4" height="2"
                        href="{uri}"/>
                 <g id="layer0" transform="translate(10 5)">
                   <rect x="0" y="0" width="10" height="5" stroke="#000000" stroke-width="1"/>
                 </g>
               </svg>"##
        );
        let document = from_svg(&svg).unwrap();
        let layer = document.layers().next().unwrap();
        assert!((layer.transform.angle).abs() < 1e-12);
        assert!((layer.transform.offset - Vec2::new(20.0, 10.0)).hypot() < 1e-9);
        let leaf = document.leaves().next().unwrap();
        assert_eq!(leaf.bounding_box(), Rect::new(20.0, 10.0, 40.0, 20.0));
        assert!((leaf.object.style.stroke_width - 2.0).abs() < 1e-9);
        let background = document.background.unwrap();
        assert_eq!(background.bounding_box(), Rect::new(6.0, 8.0, 14.0, 12.0));
    }

    #[test]
    fn レイヤーの外の図形は続くものどうしで重なり順を保つ() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <path d="M0,0 L1,0" stroke="#000000"/>
             <path d="M2,0 L3,0" stroke="#000000"/>
             <g id="layer1"><path d="M4,0 L5,0" stroke="#000000"/></g>
             <path d="M6,0 L7,0" stroke="#000000"/>
             <title>t</title>
             <use href="#x"/>
             <path d="M8,0 L9,0" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let layers: Vec<_> = document.layers().collect();
        let summary: Vec<_> = layers
            .iter()
            .map(|layer| (layer.name.as_deref(), layer.children.len()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (Some("layer0"), 2),
                (Some("layer1"), 1),
                (Some("layer2"), 2)
            ],
            "`<g>` のあとは別のレイヤー、読めない要素は続きを区切らない"
        );
        let xs: Vec<f64> = document.leaves().map(|leaf| leaf.anchor().x).collect();
        assert_eq!(xs, vec![0.0, 2.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    fn idの無いグループにも直下のgのidと重ならない名前を付ける() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <path d="M0,0 L1,0" stroke="#000000"/>
             <g><path d="M2,0 L3,0" stroke="#000000"/></g>
             <path d="M4,0 L5,0" stroke="#000000"/>
             <g id="layer2"><path d="M6,0 L7,0" stroke="#000000"/></g>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let names: Vec<_> = document
            .layers()
            .map(|layer| layer.name.as_deref())
            .collect();
        assert_eq!(
            names,
            vec![
                Some("layer0"),
                Some("layer1"),
                Some("layer3"),
                Some("layer2")
            ]
        );
    }

    #[test]
    fn 図形だけのファイルはlayer0の1枚になる() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <path d="M0,0 L1,0" stroke="#000000"/>
             <rect x="2" y="2" width="3" height="3" stroke="#000000"/>
           </svg>"##;
        let document = from_svg(svg).unwrap();
        let layers: Vec<_> = document.layers().collect();
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].name.as_deref(), Some("layer0"));
        assert_eq!(layers[0].children.len(), 2);
    }

    fn skipped_of(svg: &str) -> usize {
        read_svg(svg, None).unwrap().skipped
    }

    #[test]
    fn 数えない要素は飛ばした数に入れない() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"
                          xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"
                          width="100" height="100">
             <title>t</title><desc>d</desc><metadata>m</metadata>
             <sodipodi:namedview/>
             <defs/><style>  </style>
             <g></g><g>   </g>
           </svg>"##;
        assert_eq!(skipped_of(svg), 0);
    }

    #[test]
    fn 中身のあるdefsとstyleは1と数える() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <defs><linearGradient id="g"><stop offset="0"/><stop offset="1"/></linearGradient></defs>
             <style>.a { fill: red; }</style>
           </svg>"##;
        assert_eq!(skipped_of(svg), 2);
    }

    #[test]
    fn 読めない要素は入れ子のgの中でも数える() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <use href="#a"/>
             <path/>
             <a href="#b"><rect width="10" height="10"/><rect width="10" height="10"/></a>
             <g><use href="#c"/><defs><linearGradient id="g"/></defs></g>
             <g><path d="M0,0 L1,1"/><use href="#d"/></g>
           </svg>"##;
        let read = read_svg(svg, None).unwrap();
        // use, 壊れた path, 中身ごと1と数える a, 入れ子の g の use と defs, 図形と同じ g の use。
        assert_eq!(read.skipped, 6);
        assert_eq!(read.document.leaf_count(), 1);
    }

    #[test]
    fn viewboxつきのファイルは書き直して読み直しても変わらない() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"
                          viewBox="10 20 100 50">
             <g id="base" transform="translate(5 6) rotate(30)">
               <rect x="0" y="0" width="10" height="5" stroke="#112233" stroke-width="2"/>
               <path d="M1,2 L3,4" stroke="#000000"/>
             </g>
             <path d="M10,20 L20,30" stroke="#445566"/>
           </svg>"##;
        let first = from_svg(svg).unwrap();
        let written = to_svg(&first);
        let second = from_svg(&written).unwrap();
        assert_eq!(second.canvas, first.canvas);

        let first_layers: Vec<_> = first.layers().collect();
        let second_layers: Vec<_> = second.layers().collect();
        assert_eq!(first_layers.len(), second_layers.len());
        for (a, b) in first_layers.iter().zip(&second_layers) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.children.len(), b.children.len());
            assert!((a.transform.angle - b.transform.angle).abs() < 1e-5);
            assert!((a.transform.offset - b.transform.offset).hypot() < 1e-5);
        }
        assert_eq!(first.leaf_count(), second.leaf_count());
        for (a, b) in first.leaves().zip(second.leaves()) {
            assert!(
                close(a.anchor(), b.anchor()),
                "{:?} / {:?}",
                a.anchor(),
                b.anchor()
            );
            let (ba, bb) = (a.bounding_box(), b.bounding_box());
            for (x, y) in [
                (ba.x0, bb.x0),
                (ba.y0, bb.y0),
                (ba.x1, bb.x1),
                (ba.y1, bb.y1),
            ] {
                assert!((x - y).abs() < 1e-5, "{ba:?} / {bb:?}");
            }
        }
        assert!(matches!(second.nth_leaf(0).unwrap().shape, Shape::Rect(_)));
        assert!(matches!(second.nth_leaf(1).unwrap().shape, Shape::Path(_)));
    }
}
