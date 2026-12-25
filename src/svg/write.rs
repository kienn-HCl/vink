//! SVG の書き出し (§4.4 の `:w`)。
//!
//! パスの `d` 属性は kurbo の [`BezPath::to_svg`](kurbo::BezPath::to_svg) がそのまま出すので、
//! ここが組み立てるのは外側の要素だけで済む。

use std::fmt::Write as _;

use kurbo::{Point, Vec2};
use peniko::Color;

use super::SODIPODI_NS;
use crate::document::{Document, Group, Image, Node, Object, Rigid, Shape, Style, Text, hex};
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
pub(super) fn number(value: f64) -> String {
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

/// 属性値に入ると困る文字を実体参照に置き換える。
pub(super) fn escape(s: &str) -> String {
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
