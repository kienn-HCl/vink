//! 埋め込みフォントによるテキスト描画。
//!
//! 整形 (どの字形をどこに置くか) はここで済ませ、skrifa で字形IDと送り幅を引いて、
//! グリフ列を [`Frame::glyphs`] に渡す。輪郭の取り出しとヒンティングは vello_cpu が持つ。
//!
//! フォントはバイナリに埋め込む。OS のフォント検出に依存しないので、Linux と Windows で
//! 同じ表示になり (§2)、プラットフォーム依存コードも増えない。
//! ASCII は等幅の DejaVu Sans Mono で、それ以外 (日本語のファイル名やコマンドラインに打った字) は
//! 本文用に同梱した Noto Sans JP で描く (M13)。ステータスラインは1行で組版もしないので、
//! 整形は文字送りの単純な積算で足りる。

use std::collections::HashMap;
use std::sync::Arc;

use kurbo::{Affine, Point};
use peniko::{Blob, Color, FontData};
use skrifa::instance::{LocationRef, Size as FontSize};
use skrifa::raw::ReadError;
use skrifa::{FontRef, MetadataProvider};
use vello_cpu::Glyph;

use super::Frame;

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

/// どちらのフォントの字形か。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Face {
    Primary,
    Fallback,
}

/// ASCII 以外の字を引く代わりのフォント (M13)。
///
/// 引く字は少ないので先に引いておかず、要るたびに文字コードの表を引く。
#[derive(Debug, Clone)]
struct Fallback {
    data: FontData,
    bytes: &'static [u8],
}

impl Fallback {
    fn glyph(&self, ch: char) -> Option<GlyphInfo> {
        let font_ref = FontRef::new(self.bytes).ok()?;
        let id = font_ref.charmap().map(ch)?;
        let upem = f32::from(
            font_ref
                .metrics(FontSize::unscaled(), LocationRef::default())
                .units_per_em,
        );
        let advance = font_ref
            .glyph_metrics(FontSize::unscaled(), LocationRef::default())
            .advance_width(id)
            .unwrap_or(0.0)
            / upem;
        Some(GlyphInfo {
            id: id.to_u32(),
            advance,
        })
    }
}

/// 字形IDと寸法を引けるフォント。
#[derive(Debug, Clone)]
pub struct Font {
    data: FontData,
    glyphs: HashMap<char, GlyphInfo>,
    fallback: Option<Fallback>,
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
            fallback: None,
            ascent: metrics.ascent / upem,
            descent: metrics.descent / upem,
        })
    }

    /// 自分に無い字を `bytes` のフォントで描くようにする。寸法 (上端・下端) は自分のものを使う。
    pub fn with_fallback(mut self, bytes: &'static [u8]) -> Result<Self, ReadError> {
        FontRef::new(bytes)?;
        self.fallback = Some(Fallback {
            data: FontData::new(Blob::new(Arc::new(bytes)), 0),
            bytes,
        });
        Ok(self)
    }

    fn glyph(&self, ch: char) -> Option<(Face, GlyphInfo)> {
        if let Some(glyph) = self.glyphs.get(&ch) {
            return Some((Face::Primary, *glyph));
        }
        // 制御文字は代わりのフォントにも無いが、`?` も出さない。
        if ch.is_control() {
            return None;
        }
        if let Some(glyph) = self.fallback.as_ref().and_then(|f| f.glyph(ch)) {
            return Some((Face::Fallback, glyph));
        }
        self.glyphs.get(&FALLBACK).map(|g| (Face::Primary, *g))
    }

    /// 指定サイズで描いたときの幅。
    pub fn width(&self, text: &str, size: f64) -> f64 {
        let em: f32 = text
            .chars()
            .filter_map(|c| self.glyph(c))
            .map(|(_, g)| g.advance)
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
    ///
    /// フォントが切り替わるところで字の列を分け、それぞれを1回で描く。
    pub fn draw(&self, frame: &mut Frame, text: &str, origin: Point, size: f64, color: Color) {
        let mut x = 0.0f32;
        let mut runs: Vec<(Face, Vec<Glyph>)> = Vec::new();
        for (face, g) in text.chars().filter_map(|c| self.glyph(c)) {
            let glyph = Glyph {
                id: g.id,
                x,
                y: 0.0,
            };
            x += g.advance * size as f32;
            match runs.last_mut() {
                Some((last, glyphs)) if *last == face => glyphs.push(glyph),
                _ => runs.push((face, vec![glyph])),
            }
        }

        for (face, glyphs) in runs {
            let data = match (face, &self.fallback) {
                (Face::Fallback, Some(fallback)) => &fallback.data,
                _ => &self.data,
            };
            frame.glyphs(
                data,
                size as f32,
                Affine::translate((origin.x, origin.y)),
                color,
                glyphs.into_iter(),
            );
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
    fn 日本語は代わりのフォントで引く() {
        let font = font();
        assert_eq!(
            font.glyph('あ').unwrap().0,
            Face::Primary,
            "代わりが無ければ ?"
        );
        let font = font.with_fallback(crate::text::BUNDLED_BYTES).unwrap();
        let (face, glyph) = font.glyph('あ').unwrap();
        assert_eq!(face, Face::Fallback);
        assert_ne!(glyph.id, font.glyphs[&FALLBACK].id);
        assert_eq!(
            font.glyph('a').unwrap().0,
            Face::Primary,
            "ASCII は等幅のまま"
        );
        // 全角は半角2文字ぶん弱 (DejaVu Sans Mono の送りは 0.6em)。
        assert!(font.width("あ", 10.0) > font.width("a", 10.0));
    }

    #[test]
    fn ステータスラインで使う文字がすべて揃っている() {
        let font = font();
        for ch in "NORMAL DRAW VISUAL COMMAND ()0123456789,|<>-Cr".chars() {
            assert!(font.glyphs.contains_key(&ch), "{ch} が引けない");
        }
    }
}
