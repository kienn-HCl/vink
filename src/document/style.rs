//! 線と塗り (§4.4)。

use peniko::Color;

/// 線と塗りの指定。`:stroke` `:fill` で変更する (§4.4)。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// `None` は線なし (`stroke="none"`)。塗りと同じ形。
    pub stroke: Option<Color>,
    pub stroke_width: f64,
    pub fill: Option<Color>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            stroke: Some(Color::BLACK),
            stroke_width: 2.0,
            fill: None,
        }
    }
}

/// スタイルの部分的な変更 (§4.4 の `:fill` `:stroke`)。
///
/// 指定した属性だけを変え、残りは対象ごとの元の値を保つ。複数の対象に当てても、
/// 線の色だけを変えたつもりで線幅や塗りまで揃ってしまうことがない。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StylePatch {
    /// 外側の `None` は「変えない」、`Some(None)` は「線なしにする」。
    pub stroke: Option<Option<Color>>,
    pub stroke_width: Option<f64>,
    /// 外側の `None` は「変えない」、`Some(None)` は「塗りなしにする」。
    pub fill: Option<Option<Color>>,
}

impl StylePatch {
    pub fn apply(self, style: Style) -> Style {
        Style {
            stroke: self.stroke.unwrap_or(style.stroke),
            stroke_width: self.stroke_width.unwrap_or(style.stroke_width),
            fill: self.fill.unwrap_or(style.fill),
        }
    }
}

/// 色を `#rrggbb` で書く。
pub fn hex(color: Color) -> String {
    let c = color.to_rgba8();
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}
