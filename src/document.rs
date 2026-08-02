//! ドキュメントモデル (仕様書 §3.1)。
//!
//! ルート → レイヤー → オブジェクト の階層。SVG のシーングラフに対応させてあり、
//! レイヤーは `<g>`、オブジェクトは `<path>` などに落ちる。
//!
//! §3.1 は「すべての編集を Command として表現し undoツリーに積む」ことも要求するが、
//! その層は M3 で被せる。M2 の時点ではドローモードが確定したパスを push するだけで、
//! 編集履歴は持たない。

use std::path::PathBuf;

use vello::kurbo::{BezPath, Size};
use vello::peniko::Color;

/// キャンバスサイズの既定値。仕様に定めがないので暫定 (§9)。`:resize WxH` で変更する (M4)。
pub const DEFAULT_CANVAS: Size = Size::new(800.0, 600.0);

/// オブジェクトの識別子。生成順に振る (§3.1)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub u64);

/// 線と塗りの指定。`:stroke` `:fill` で変更できるようにするのは M6。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub stroke: Color,
    pub stroke_width: f64,
    pub fill: Option<Color>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            stroke: Color::BLACK,
            stroke_width: 2.0,
            fill: None,
        }
    }
}

/// 描画されるもの。矩形・楕円・グループ (§3.1) は対応する挿入コマンドと一緒に足す。
#[derive(Debug, Clone)]
pub enum Shape {
    Path(BezPath),
}

/// §3.1 が要求する生成順の ID を振ってあるが、読むのは
/// オブジェクトを対象に取る操作 (`w` `b` モーション、オペレータ) が入る M3 から。
#[allow(dead_code, reason = "id を参照するのは M3 のオブジェクト操作から")]
#[derive(Debug, Clone)]
pub struct Object {
    pub id: ObjectId,
    pub shape: Shape,
    pub style: Style,
}

#[derive(Debug, Clone)]
pub struct Layer {
    pub name: String,
    pub objects: Vec<Object>,
}

impl Layer {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            objects: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Document {
    /// キャンバスの論理サイズ。SVG の width/height と viewBox になる。
    pub canvas: Size,
    layers: Vec<Layer>,
    /// 追記先のレイヤー。`o` で新レイヤーを作る (M3) までは常に0。
    active_layer: usize,
    /// 次に振る ID。
    next_id: u64,
    /// `:w` の保存先。一度も保存していなければ `None`。
    pub file: Option<PathBuf>,
    /// 最後の保存以降に変更があるか。
    modified: bool,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            canvas: DEFAULT_CANVAS,
            layers: vec![Layer::new("layer0")],
            active_layer: 0,
            next_id: 0,
            file: None,
            modified: false,
        }
    }
}

impl Document {
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub fn is_modified(&self) -> bool {
        self.modified
    }

    pub fn mark_saved(&mut self) {
        self.modified = false;
    }

    /// レイヤーをまたいだオブジェクトの総数。
    #[allow(dead_code, reason = "いまはテストからのみ使う。ステータス表示は M4")]
    pub fn object_count(&self) -> usize {
        self.layers.iter().map(|l| l.objects.len()).sum()
    }

    /// 追記先のレイヤーにオブジェクトを追加し、振った ID を返す。
    pub fn insert(&mut self, shape: Shape, style: Style) -> ObjectId {
        let id = ObjectId(self.next_id);
        self.next_id += 1;
        self.layers[self.active_layer]
            .objects
            .push(Object { id, shape, style });
        self.modified = true;
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::kurbo::Point;

    fn line() -> Shape {
        let mut path = BezPath::new();
        path.move_to(Point::ZERO);
        path.line_to(Point::new(8.0, 8.0));
        Shape::Path(path)
    }

    #[test]
    fn 既定のドキュメントはレイヤーを1枚持つ() {
        let doc = Document::default();
        assert_eq!(doc.layers().len(), 1);
        assert_eq!(doc.object_count(), 0);
        assert!(!doc.is_modified());
    }

    #[test]
    fn idは生成順に振られる() {
        let mut doc = Document::default();
        assert_eq!(doc.insert(line(), Style::default()), ObjectId(0));
        assert_eq!(doc.insert(line(), Style::default()), ObjectId(1));
        assert_eq!(doc.object_count(), 2);
    }

    #[test]
    fn 挿入すると変更済みになり保存でクリアされる() {
        let mut doc = Document::default();
        doc.insert(line(), Style::default());
        assert!(doc.is_modified());
        doc.mark_saved();
        assert!(!doc.is_modified());
    }
}
