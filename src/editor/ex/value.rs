//! コマンドの引数の読み方。

use peniko::Color;

use crate::editor::Error;

pub(super) fn bad_color(text: &str) -> Error {
    Error::from(format!("bad color: {}", text.trim()))
}

/// 見つからないフォントのエラー。
pub(super) fn no_font(name: &str) -> Error {
    Error::from(format!("no such font: {name}"))
}

pub(super) fn parse_positive(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| *v > 0.0)
}

/// 塗りや線の指定を読む。`#RRGGBB` か、`none` で「無し」(§4.4)。読めなければ `None`。
pub(super) fn parse_paint(text: &str) -> Option<Option<Color>> {
    match text.trim() {
        "none" => Some(None),
        color => parse_color(color).map(Some),
    }
}

/// `#RRGGBB` を読む (§4.4)。
pub(in crate::editor) fn parse_color(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some(Color::from_rgb8(byte(0)?, byte(2)?, byte(4)?))
}

/// `:move X Y` の引数を読む。空白かカンマで区切る。
pub(super) fn parse_pair(text: &str) -> Option<(f64, f64)> {
    let mut parts = text
        .split([' ', ',', '\t'])
        .filter(|part| !part.is_empty())
        .map(str::parse::<f64>);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(x)), Some(Ok(y)), None) => Some((x, y)),
        _ => None,
    }
}
