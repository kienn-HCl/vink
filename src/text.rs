//! 本文の整形 (仕様書 §3.1 のテキスト、M13)。
//!
//! テキストのオブジェクトが「どの字形をどこに置くか」と「どれだけの大きさを占めるか」を
//! 出す。整形は parley (中の HarfRust) に任せ、ここはフォントの集め方と結果の写しを持つ。
//!
//! フォントは2か所から集める (§9 の「M13 の設計」)。
//!
//! - **同梱** — Noto Sans JP をバイナリに埋め込み、必ず登録する。どこで開いても同じに描ける
//!   最後の受け皿。
//! - **OS** — Linux では fontconfig、Windows では DirectWrite から列挙する (fontique)。
//!   fontconfig はリンクせず実行時に読み込むので、入っていない環境でも同梱だけで動く。
//!
//! 字が無いときは「選んだフォント → 同梱 → OS の代わりのフォント」の順に探す。同梱を OS より
//! 先にするのは、同じファイルがどの PC でも同じに見えるようにするため。
//!
//! 整形の結果はキャッシュする。当たり判定・代表点・描画のたびに同じ文字列を整形し直さないため。
//! テストでは OS のフォントを読まない。結果が手元の環境で変わらないように。

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use kurbo::Rect;
use parley::fontique::{Blob, Collection, CollectionOptions, Language, SourceCache};
use parley::{
    FontContext, FontData, FontFamily, FontFamilyName, LayoutContext, PositionedLayoutItem,
    StyleProperty,
};

/// 同梱フォントのファミリー名。SVG の `font-family` にもこの名前で出る。
pub const BUNDLED_FAMILY: &str = "Noto Sans JP";

/// 同梱フォントのバイト列。ライセンスは `assets/NotoSansJP.LICENSE` (OFL)。
///
/// `const` にしないこと。`const` は使う箇所ごとに中身が複製されうり、実際に 4.5MB が2つ入った。
pub static BUNDLED_BYTES: &[u8] = include_bytes!("../assets/NotoSansJP-Regular.otf");

/// 文字の大きさの既定値 (キャンバスの単位)。仕様に定めがないので暫定 (§9)。
pub const DEFAULT_SIZE: f64 = 24.0;

/// 整形の結果をいくつまで覚えるか。超えたら全部捨てて覚え直す。
const CACHE_LIMIT: usize = 1024;

/// 整形した結果。座標は「1行目のベースラインの左端が原点、y は下向き」。
#[derive(Debug)]
pub struct Layout {
    pub runs: Vec<GlyphRun>,
    /// 字の並ぶ範囲。x は 0 から送り幅の合計まで、y は1行目の上端 (負) から最後の行の下端まで。
    pub bounds: Rect,
    /// 各行のベースラインの y。1行目が 0 で、下の行ほど大きい (改行のある文字)。
    pub baselines: Vec<f64>,
}

/// 同じフォント・同じ大きさで続く字形の列。描画はこの単位で渡す。
#[derive(Debug)]
pub struct GlyphRun {
    pub font: FontData,
    pub size: f32,
    /// 可変フォントの軸の位置 (正規化した値のビット列)。静的なフォントでは空。
    pub coords: Vec<i16>,
    pub glyphs: Vec<Glyph>,
}

/// 1つの字形と、その置き場所 (ベースラインの左端)。
#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

/// フォントの集まりと、整形の作業領域。プロセスで1つだけ持つ。
struct Fonts {
    font_cx: FontContext,
    layout_cx: LayoutContext<()>,
    cache: HashMap<(String, String, u64), Arc<Layout>>,
    /// 選べるファミリー名 (重複なし、名前の順)。初めて要るときに作る。
    families: Option<Arc<Vec<String>>>,
}

static FONTS: LazyLock<Mutex<Fonts>> = LazyLock::new(|| Mutex::new(Fonts::new()));

impl Fonts {
    fn new() -> Self {
        let mut collection = Collection::new(CollectionOptions {
            shared: false,
            // テストは手元の OS のフォントに左右されないよう、同梱だけで動かす。
            system_fonts: !cfg!(test),
        });
        collection.register_fonts(Blob::new(Arc::new(BUNDLED_BYTES)), None);
        Self {
            font_cx: FontContext {
                collection,
                source_cache: SourceCache::default(),
            },
            layout_cx: LayoutContext::new(),
            cache: HashMap::new(),
            families: None,
        }
    }

    fn layout(&mut self, content: &str, family: &str, size: f64) -> Arc<Layout> {
        let key = (content.to_owned(), family.to_owned(), size.to_bits());
        if let Some(layout) = self.cache.get(&key) {
            return Arc::clone(layout);
        }
        let layout = Arc::new(self.build(content, family, size));
        if self.cache.len() >= CACHE_LIMIT {
            self.cache.clear();
        }
        self.cache.insert(key, Arc::clone(&layout));
        layout
    }

    fn build(&mut self, content: &str, family: &str, size: f64) -> Layout {
        // 選んだフォント → 同梱。どちらにも無い字は parley が OS の代わりのフォントを探す。
        let stack = [
            FontFamilyName::Named(Cow::Borrowed(family)),
            FontFamilyName::Named(Cow::Borrowed(BUNDLED_FAMILY)),
        ];
        let stack: &[FontFamilyName] = if family == BUNDLED_FAMILY {
            &stack[1..]
        } else {
            &stack
        };
        let mut builder = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, content, 1.0, false);
        builder.push_default(StyleProperty::FontFamily(FontFamily::List(Cow::Borrowed(
            stack,
        ))));
        builder.push_default(StyleProperty::FontSize(size as f32));
        // 漢字を日本語の字形で出す (同じ符号でも中国語の字形を持つフォントがある)。
        builder.push_default(StyleProperty::Locale(Language::parse("ja").ok()));
        let mut layout: parley::Layout<()> = builder.build(content);
        layout.break_all_lines(None);

        let mut runs = Vec::new();
        let mut bounds: Option<Rect> = None;
        let mut baselines = Vec::new();
        let first_baseline = f64::from(layout.first_baseline().unwrap_or(0.0));
        for line in layout.lines() {
            let metrics = line.metrics();
            baselines.push(f64::from(metrics.baseline) - first_baseline);
            let top = f64::from(metrics.block_min_coord) - first_baseline;
            let bottom = f64::from(metrics.block_max_coord) - first_baseline;
            let line_rect = Rect::new(0.0, top, f64::from(metrics.advance), bottom);
            bounds = Some(bounds.map_or(line_rect, |b| b.union(line_rect)));
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let run = glyph_run.run();
                let glyphs = glyph_run
                    .positioned_glyphs()
                    .map(|g| Glyph {
                        id: g.id,
                        x: g.x,
                        y: g.y - first_baseline as f32,
                    })
                    .collect();
                runs.push(GlyphRun {
                    font: run.font().clone(),
                    size: run.font_size(),
                    coords: run
                        .normalized_coords()
                        .iter()
                        .map(|c| c.to_bits())
                        .collect(),
                    glyphs,
                });
            }
        }
        // 空の文字列でも大きさを持たせる。カーソルを合わせて消せるように。
        let bounds = bounds
            .filter(|b| b.width() > 0.0)
            .unwrap_or_else(|| Rect::new(0.0, -size * 0.88, size * 0.5, size * 0.12));
        if baselines.is_empty() {
            baselines.push(0.0);
        }
        Layout {
            runs,
            bounds,
            baselines,
        }
    }

    fn families(&mut self) -> Arc<Vec<String>> {
        if let Some(families) = &self.families {
            return Arc::clone(families);
        }
        let mut names: Vec<String> = self
            .font_cx
            .collection
            .family_names()
            .map(str::to_owned)
            .collect();
        names.sort();
        names.dedup();
        let names = Arc::new(names);
        self.families = Some(Arc::clone(&names));
        names
    }
}

fn fonts() -> std::sync::MutexGuard<'static, Fonts> {
    // 整形の途中で落ちても中身は壊れない (キャッシュに入る前に落ちる) ので、毒は気にしない。
    FONTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `content` を `family` の `size` で整形する。同じ組み合わせは2回目から覚えた結果を返す。
pub fn layout(content: &str, family: &str, size: f64) -> Arc<Layout> {
    fonts().layout(content, family, size)
}

/// `content` を1行として並べたときの送り幅。空なら 0 (空の整形結果は打つ位置の目安の幅を持つため)。
pub fn advance(content: &str, family: &str, size: f64) -> f64 {
    if content.is_empty() {
        0.0
    } else {
        layout(content, family, size).bounds.x1
    }
}

/// 選べるファミリー名。同梱と OS のフォントを合わせ、名前の順に並べる。
pub fn families() -> Arc<Vec<String>> {
    fonts().families()
}

/// 名前からファミリーを引く。大文字と小文字は区別しない。見つかれば正式な綴りを返す。
pub fn find_family(name: &str) -> Option<String> {
    let name = name.trim();
    families()
        .iter()
        .find(|family| family.eq_ignore_ascii_case(name))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 同梱フォントが選べる() {
        assert_eq!(find_family("noto sans jp").as_deref(), Some(BUNDLED_FAMILY));
        assert!(families().iter().any(|f| f == BUNDLED_FAMILY));
    }

    #[test]
    fn 日本語を整形できる() {
        let layout = layout("漢字とかな", BUNDLED_FAMILY, 20.0);
        let glyphs: usize = layout.runs.iter().map(|r| r.glyphs.len()).sum();
        assert_eq!(glyphs, 5);
        // 全角の字はおおよそ 1em 幅。
        assert!(
            (layout.bounds.width() - 100.0).abs() < 1.0,
            "{:?}",
            layout.bounds
        );
        // ベースラインが原点なので、上端は負、下端は正。
        assert!(layout.bounds.y0 < 0.0 && layout.bounds.y1 > 0.0);
        assert!(
            layout
                .runs
                .iter()
                .all(|r| r.glyphs.iter().all(|g| g.id != 0))
        );
    }

    #[test]
    fn 無いフォントを指しても同梱で描ける() {
        let layout = layout("abc", "No Such Font", 10.0);
        assert!(
            layout
                .runs
                .iter()
                .all(|r| r.glyphs.iter().all(|g| g.id != 0))
        );
        assert!(layout.bounds.width() > 0.0);
    }

    #[test]
    fn 字は左から右へ並ぶ() {
        let layout = layout("ab", BUNDLED_FAMILY, 10.0);
        let xs: Vec<f32> = layout
            .runs
            .iter()
            .flat_map(|r| r.glyphs.iter().map(|g| g.x))
            .collect();
        assert_eq!(xs.len(), 2);
        assert_eq!(xs[0], 0.0);
        assert!(xs[1] > xs[0]);
    }

    #[test]
    fn 空の文字列にも大きさがある() {
        let layout = layout("", BUNDLED_FAMILY, 10.0);
        assert!(layout.bounds.width() > 0.0 && layout.bounds.height() > 0.0);
    }

    #[test]
    fn 同じ整形は覚えた結果を返す() {
        let a = layout("same", BUNDLED_FAMILY, 12.0);
        let b = layout("same", BUNDLED_FAMILY, 12.0);
        assert!(Arc::ptr_eq(&a, &b));
    }
}
