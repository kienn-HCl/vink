//! SVG の読み込み (§3.5、§4.4 の `:e`)。

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use kurbo::{Affine, BezPath, Ellipse, Point, Rect, Size, Vec2};
use peniko::Color;

use super::{ReadError, ReadSvg, SODIPODI_NS, SVG_NS};
use crate::document::{
    DEFAULT_CANVAS, Document, Group, Image, Node, Rigid, Shape, Style, Text, fit_centered,
};
use crate::image::ImageData;
use crate::text::BUNDLED_FAMILY;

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
///
/// `base` は `<image>` の相対パスを引く起点 (無ければカレント)。
pub(super) fn read_svg(text: &str, base: Option<&Path>) -> Result<ReadSvg, ReadError> {
    let xml = roxmltree::Document::parse(text).map_err(ReadError::Parse)?;
    let root = xml.root_element();
    if !root.has_tag_name("svg") {
        return Err(ReadError::NotSvg);
    }

    let (canvas, view_box) = canvas_and_transform(root);
    let mut reader = Reader {
        document: Document::default(),
        base,
        skipped: 0,
    };
    reader.document.canvas = canvas;

    // `<svg>` に書いた線と塗りも子へ継承する。何も書いていなければ SVG の初期値
    // (塗りは黒、線は無し、線の太さは 1) から始める。vink の新しく描くものの既定
    // (ペン) を当てると、他のツールで作ったファイルの見た目が変わってしまう (§9)。
    let base_style = parse_style(root, &SVG_INITIAL_STYLE);
    let mut names = LayerNames::new(root);

    let mut layers: Vec<Group> = Vec::new();
    // レイヤーの外に続く図形を入れるレイヤーの位置。`<g>` が来たら区切る。
    let mut run: Option<usize> = None;
    for node in root.children().filter(roxmltree::Node::is_element) {
        if !is_svg_element(node) {
            continue;
        }
        if node.has_tag_name("image") && node.attribute("data-vink") == Some("background") {
            // 下敷きは木に入れない。2つ以上あれば最後のものを使う。
            if let Some(Shape::Image(image)) = reader.parse_image(node) {
                let transform = parse_transform(node.attribute("transform"));
                reader.document.background = Some(Image {
                    affine: view_box * transform * image.affine,
                    data: image.data,
                });
            } else {
                reader.skipped += 1;
            }
        } else if node.has_tag_name("g") {
            let name = id_of(node).unwrap_or_else(|| names.fresh());
            let mut layer = reader.document.new_layer(name);
            let (rigid, rest) =
                Rigid::split(view_box * parse_transform(node.attribute("transform")));
            layer.transform = rigid;
            let style = parse_style(node, &base_style);
            layer.children = reader.read_children(node, &style, rest);
            layer.hidden = is_display_none(node);
            layer.locked = node.attribute((SODIPODI_NS, "insensitive")) == Some("true");
            layers.push(layer);
            run = None;
        } else if let Some(read) = reader.read_node(node, &base_style, view_box) {
            // レイヤーの外の図形は、続くものどうしを1枚のレイヤーにまとめる。
            let index = match run {
                Some(index) => index,
                None => {
                    layers.push(reader.document.new_layer(names.fresh()));
                    let index = layers.len() - 1;
                    run = Some(index);
                    index
                }
            };
            layers[index].push(read);
        }
    }
    reader.document.replace_layers(layers);
    Ok(ReadSvg {
        document: reader.document,
        skipped: reader.skipped,
    })
}

/// 名前の無いレイヤーに付ける名前 (`layerN`)。
///
/// ファイルにある直下の `<g id>` (後ろに出てくるものも含む) とぶつからないようにする。
struct LayerNames {
    used: HashSet<String>,
    next: usize,
}

impl LayerNames {
    fn new(root: roxmltree::Node) -> Self {
        let used = root
            .children()
            .filter(roxmltree::Node::is_element)
            .filter(|node| is_svg_element(*node) && node.has_tag_name("g"))
            .filter_map(id_of)
            .collect();
        Self { used, next: 0 }
    }

    fn fresh(&mut self) -> String {
        loop {
            let name = format!("layer{}", self.next);
            self.next += 1;
            if self.used.insert(name.clone()) {
                return name;
            }
        }
    }
}

/// 読み込みの途中の状態。木を辿るあいだ持ち回る。
struct Reader<'a> {
    document: Document,
    /// `<image>` の相対パスを引く起点。
    base: Option<&'a Path>,
    /// 読めずに飛ばした要素の数 (§3.5)。
    skipped: usize,
}

impl Reader<'_> {
    /// 子の要素を読む。`bake` は親が自分の変換に持てなかった残りで、子の座標へ焼き込む。
    fn read_children(
        &mut self,
        parent: roxmltree::Node,
        inherited: &Style,
        bake: Affine,
    ) -> Vec<Node> {
        parent
            .children()
            .filter(roxmltree::Node::is_element)
            .filter_map(|node| self.read_node(node, inherited, bake))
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
        &mut self,
        node: roxmltree::Node,
        inherited: &Style,
        bake: Affine,
    ) -> Option<Node> {
        if !is_svg_element(node) {
            return None;
        }
        match node.tag_name().name() {
            "title" | "desc" | "metadata" => return None,
            "defs" | "style" => {
                if has_content(node) {
                    self.skipped += 1;
                }
                return None;
            }
            _ => {}
        }
        let mut style = parse_style(node, inherited);
        let affine = bake * parse_transform(node.attribute("transform"));
        if node.has_tag_name("g") {
            let (rigid, rest) = Rigid::split(affine);
            let mut group = self.document.new_group(rigid);
            group.name = id_of(node);
            group.children = self.read_children(node, &style, rest);
            return (!group.children.is_empty()).then_some(Node::Group(group));
        }
        let parsed = if node.has_tag_name("image") {
            self.parse_image(node)
        } else if node.has_tag_name("text") {
            parse_text(node)
        } else {
            parse_shape(node)
        };
        let Some(mut shape) = parsed else {
            self.skipped += 1;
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
        Some(Node::Object(self.document.new_object(shape, style)))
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
    fn parse_image(&self, node: roxmltree::Node) -> Option<Shape> {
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
            let path = match self.base {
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
        let fit = if stretches(node) {
            Affine::scale_non_uniform(width / pixels.width, height / pixels.height)
        } else {
            fit_centered(pixels, Size::new(width, height))
        };
        Some(Shape::Image(Image {
            affine: Affine::translate((x, y)) * fit,
            data: Arc::new(data),
        }))
    }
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
    let fit = if stretches(root) {
        Affine::scale_non_uniform(
            canvas.width / view_box.width(),
            canvas.height / view_box.height(),
        )
    } else {
        fit_centered(view_box.size(), canvas)
    };
    let affine = fit * Affine::translate((-view_box.x0, -view_box.y0));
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

/// `preserveAspectRatio="none"` で、縦横比を保たずに枠いっぱいへ引き伸ばす指定か。
fn stretches(node: roxmltree::Node) -> bool {
    node.attribute("preserveAspectRatio")
        .is_some_and(|value| value.trim() == "none")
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

/// 要素の `id`。空なら無いものとして扱う。
fn id_of(node: roxmltree::Node) -> Option<String> {
    node.attribute("id")
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// `display="none"` か、`style` の `display:none` で隠してあるか。
fn is_display_none(node: roxmltree::Node) -> bool {
    own_value(node, "display").is_some_and(|value| value.trim() == "none")
}

/// SVG の線と塗りの初期値。属性が何も書かれていない要素はこう描かれる。
const SVG_INITIAL_STYLE: Style = Style {
    stroke: None,
    stroke_width: 1.0,
    fill: Some(Color::BLACK),
};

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

/// 要素に書かれた指定の値。`style` 属性の「名前: 値」を、同じ名前の属性より優先する。
/// `style` に同じ名前が2つ以上あれば後ろのもの。
fn own_value<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.attribute("style")
        .into_iter()
        .flat_map(|style| style.split(';'))
        .filter_map(|declaration| declaration.split_once(':'))
        .rfind(|(key, _)| key.trim() == name)
        .map(|(_, value)| value.trim())
        .or_else(|| node.attribute(name))
}

/// 要素か、いちばん近い祖先に書かれた指定の値。
fn inherited_value<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.ancestors()
        .filter(roxmltree::Node::is_element)
        .find_map(|n| own_value(n, name))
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
    let value = |name: &str| own_value(node, name);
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
pub(super) fn parse_px(text: &str) -> Option<f64> {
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
pub(super) fn parse_length(text: &str) -> Option<f64> {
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
