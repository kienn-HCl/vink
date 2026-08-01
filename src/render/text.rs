//! 埋め込みフォントによるテキスト描画。
//!
//! vello 自体は文字を持たないので、skrifa で字形IDと送り幅を引き、
//! [`vello::Scene::draw_glyphs`] にグリフ列を渡す。
//!
//! フォントはバイナリに埋め込む。OS のフォント検出に依存しないので、Linux と Windows で
//! 同じ表示になり (§2)、プラットフォーム依存コードも増えない。
//! ステータスラインは等幅で ASCII しか出さないため、整形は文字送りの単純な積算で足りる。

use std::collections::HashMap;
use std::sync::Arc;

use skrifa::instance::{LocationRef, Size as FontSize};
use skrifa::raw::ReadError;
use skrifa::{FontRef, MetadataProvider};
use vello::Scene;
use vello::kurbo::{Affine, Point};
use vello::peniko::{Blob, Color, Fill, FontData};

/// 事前に引いておく文字の範囲。ステータスラインで使うのは ASCII のみ。
const PRELOAD: std::ops::RangeInclusive<char> = ' '..='~';

/// 未知の文字の代替。
const FALLBACK: char = '?';

#[derive(Debug, Clone, Copy)]
struct GlyphInfo {
    id: u32,
    /// 送り幅。em に対する比。
    advance: f32,
}

/// 字形IDと寸法を引けるフォント。
#[derive(Debug, Clone)]
pub struct Font {
    data: FontData,
    glyphs: HashMap<char, GlyphInfo>,
    /// ベースラインから上端まで。em に対する比。
    ascent: f32,
    /// ベースラインから下端まで。em に対する比 (負の値)。
    descent: f32,
}

impl Font {
    /// TrueType/OpenType のバイト列から読み込む。
    pub fn from_bytes(bytes: &'static [u8]) -> Result<Self, ReadError> {
        let font_ref = FontRef::new(bytes)?;
        let metrics = font_ref.metrics(FontSize::unscaled(), LocationRef::default());
        let upem = f32::from(metrics.units_per_em);
        let charmap = font_ref.charmap();
        let glyph_metrics = font_ref.glyph_metrics(FontSize::unscaled(), LocationRef::default());

        let mut glyphs = HashMap::new();
        for ch in PRELOAD {
            let Some(id) = charmap.map(ch) else { continue };
            let advance = glyph_metrics.advance_width(id).unwrap_or(0.0) / upem;
            glyphs.insert(
                ch,
                GlyphInfo {
                    id: id.to_u32(),
                    advance,
                },
            );
        }

        Ok(Self {
            data: FontData::new(Blob::new(Arc::new(bytes)), 0),
            glyphs,
            ascent: metrics.ascent / upem,
            descent: metrics.descent / upem,
        })
    }

    fn glyph(&self, ch: char) -> Option<GlyphInfo> {
        self.glyphs
            .get(&ch)
            .or_else(|| self.glyphs.get(&FALLBACK))
            .copied()
    }

    /// 指定サイズで描いたときの幅。
    pub fn width(&self, text: &str, size: f64) -> f64 {
        let em: f32 = text
            .chars()
            .filter_map(|c| self.glyph(c))
            .map(|g| g.advance)
            .sum();
        f64::from(em) * size
    }

    /// 指定サイズでの行の高さ (上端から下端まで)。
    pub fn line_height(&self, size: f64) -> f64 {
        f64::from(self.ascent - self.descent) * size
    }

    /// 高さ `height` の帯の中で縦中央に置いたときの、ベースラインの y 座標。
    pub fn centered_baseline(&self, top: f64, height: f64, size: f64) -> f64 {
        top + (height - self.line_height(size)) / 2.0 + f64::from(self.ascent) * size
    }

    /// `origin` をベースラインの左端として描画する。
    pub fn draw(&self, scene: &mut Scene, text: &str, origin: Point, size: f64, color: Color) {
        let mut x = 0.0f32;
        let glyphs: Vec<_> = text
            .chars()
            .filter_map(|c| self.glyph(c))
            .map(|g| {
                let glyph = vello::Glyph {
                    id: g.id,
                    x,
                    y: 0.0,
                };
                x += g.advance * size as f32;
                glyph
            })
            .collect();

        if !glyphs.is_empty() {
            scene
                .draw_glyphs(&self.data)
                .font_size(size as f32)
                .brush(color)
                .hint(true)
                .transform(Affine::translate((origin.x, origin.y)))
                .draw(Fill::NonZero, glyphs.into_iter());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Font {
        Font::from_bytes(crate::render::FONT_BYTES).expect("埋め込みフォントの読み込みに失敗")
    }

    #[test]
    fn 埋め込みフォントを読み込める() {
        let font = font();
        assert!(font.ascent > 0.0);
        assert!(font.descent < 0.0);
    }

    #[test]
    fn 等幅なので幅は文字数に比例する() {
        let font = font();
        let one = font.width("N", 13.0);
        assert!(one > 0.0);
        assert!((font.width("NORMAL", 13.0) - one * 6.0).abs() < 1e-6);
    }

    #[test]
    fn 空文字列の幅は0() {
        assert_eq!(font().width("", 13.0), 0.0);
    }

    #[test]
    fn ステータスラインで使う文字がすべて揃っている() {
        let font = font();
        for ch in "NORMAL DRAW VISUAL COMMAND ()0123456789,|<>-Cr".chars() {
            assert!(font.glyphs.contains_key(&ch), "{ch} が引けない");
        }
    }
}
