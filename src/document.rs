//! ドキュメントモデル (仕様書 §3.1)。
//!
//! ルート → レイヤー → オブジェクト の階層。SVG のシーングラフに対応させてあり、
//! レイヤーは `<g>`、オブジェクトは `<path>` などに落ちる。
//!
//! §3.1 は「すべての編集を Command として表現し undoツリーに積む」ことも要求するが、
//! その層は M3 で被せる。M2 の時点ではドローモードが確定したパスを push するだけで、
//! 編集履歴は持たない。

use std::path::PathBuf;

use vello::kurbo::{Affine, BezPath, Point, Rect, Shape as _, Size, Vec2};
use vello::kurbo::{ParamCurveNearest as _, PathEl, PathSeg};
use vello::peniko::Color;

/// z順の位置。レイヤー順 → レイヤー内の並び順に通し番号を振ったもの。
///
/// §3.1 が「モーションのオブジェクト順序はレイヤー内のz順を正とする」と定めているので、
/// `w` / `b` の移動もオペレータの対象もこの順で数える。
pub type ZIndex = usize;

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

#[derive(Debug, Clone)]
pub struct Object {
    /// 生成順の識別子 (§3.1)。
    pub id: ObjectId,
    pub shape: Shape,
    pub style: Style,
}

impl Object {
    pub fn bounding_box(&self) -> Rect {
        match &self.shape {
            Shape::Path(path) => path.bounding_box(),
        }
    }

    /// モーションの飛び先であり、ペーストの持ち手にもなる代表点 (§4.1)。
    ///
    /// パスの始点(最初の頂点)を採る。バウンディングボックス中心だと、凹んだ形では
    /// 図形から離れた位置に落ちてしまい、`w` で飛んだ先で `dd` が空振りする。
    /// 始点なら必ず図形の上にある。
    pub fn anchor(&self) -> Point {
        match &self.shape {
            Shape::Path(path) => match path.elements().first() {
                Some(PathEl::MoveTo(point)) => *point,
                // パスが空、または MoveTo で始まっていない場合の保険。
                _ => {
                    let b = self.bounding_box();
                    Point::new(b.x0, b.y0)
                }
            },
        }
    }

    /// 点から図形までの距離。カーソル直下の判定に使う (§3.2)。
    ///
    /// 線の上に乗っているかを見たいので、塗りの内側かどうかではなく
    /// 輪郭までの距離を測る。
    pub fn distance_to(&self, point: Point) -> f64 {
        match &self.shape {
            Shape::Path(path) => path
                .segments()
                .map(|segment: PathSeg| segment.nearest(point, DISTANCE_ACCURACY).distance_sq)
                .fold(f64::INFINITY, f64::min)
                .sqrt(),
        }
    }

    pub fn translate(&mut self, delta: Vec2) {
        match &mut self.shape {
            Shape::Path(path) => path.apply_affine(Affine::translate(delta)),
        }
    }
}

/// 距離計算の許容誤差。カーソル判定はグリッド単位なので、これで十分細かい。
const DISTANCE_ACCURACY: f64 = 0.1;

/// オブジェクトの居場所。undo で元の位置へ戻せるように、レイヤーと並び順を覚える。
#[derive(Debug, Clone)]
pub struct Placement {
    pub layer: usize,
    pub index: usize,
    pub object: Object,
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

    /// レイヤーをまたいだオブジェクトの総数。z順の長さでもある。
    pub fn object_count(&self) -> usize {
        self.layers.iter().map(|l| l.objects.len()).sum()
    }

    /// 新しい ID を振ったオブジェクトを組み立てる。ドキュメントにはまだ入れない。
    ///
    /// 挿入は編集コマンド経由で行うので (§3.1)、ここでは ID の発行だけを引き受ける。
    pub fn new_object(&mut self, shape: Shape, style: Style) -> Object {
        let id = ObjectId(self.next_id);
        self.next_id += 1;
        Object { id, shape, style }
    }

    /// 追記先のレイヤーの末尾に置くときの居場所。
    pub fn append_placement(&self, object: Object) -> Placement {
        Placement {
            layer: self.active_layer,
            index: self.layers[self.active_layer].objects.len(),
            object,
        }
    }

    /// z順の位置を (レイヤー, レイヤー内の並び順) に直す。
    fn locate(&self, z: ZIndex) -> Option<(usize, usize)> {
        let mut remaining = z;
        for (layer, objects) in self.layers.iter().enumerate() {
            if remaining < objects.objects.len() {
                return Some((layer, remaining));
            }
            remaining -= objects.objects.len();
        }
        None
    }

    /// (レイヤー, レイヤー内の並び順) を z順の位置に直す。
    fn z_index(&self, layer: usize, index: usize) -> ZIndex {
        self.layers[..layer]
            .iter()
            .map(|l| l.objects.len())
            .sum::<usize>()
            + index
    }

    pub fn object_at_z(&self, z: ZIndex) -> Option<&Object> {
        let (layer, index) = self.locate(z)?;
        Some(&self.layers[layer].objects[index])
    }

    /// z順に並べたオブジェクト。
    pub fn objects_in_z_order(&self) -> impl Iterator<Item = &Object> {
        self.layers.iter().flat_map(|l| l.objects.iter())
    }

    /// ID の指す居場所を z順で返す。
    pub fn z_of(&self, id: ObjectId) -> Option<ZIndex> {
        for (layer, l) in self.layers.iter().enumerate() {
            if let Some(index) = l.objects.iter().position(|o| o.id == id) {
                return Some(self.z_index(layer, index));
            }
        }
        None
    }

    /// 指定した居場所に差し込む。undo による復元で使う。
    pub fn insert_placement(&mut self, placement: &Placement) {
        let objects = &mut self.layers[placement.layer].objects;
        let index = placement.index.min(objects.len());
        objects.insert(index, placement.object.clone());
        self.modified = true;
    }

    /// z順の位置にあるオブジェクトの居場所を、取り出さずに読む。
    /// 削除コマンドを組み立てるときに使う。
    pub fn placement_at_z(&self, z: ZIndex) -> Option<Placement> {
        let (layer, index) = self.locate(z)?;
        Some(Placement {
            layer,
            index,
            object: self.layers[layer].objects[index].clone(),
        })
    }

    /// z順の位置にあるオブジェクトを取り出す。
    pub fn take_at_z(&mut self, z: ZIndex) -> Option<Placement> {
        let (layer, index) = self.locate(z)?;
        let object = self.layers[layer].objects.remove(index);
        self.modified = true;
        Some(Placement {
            layer,
            index,
            object,
        })
    }

    /// ID の指すオブジェクトを取り出す。
    pub fn take_by_id(&mut self, id: ObjectId) -> Option<Placement> {
        let z = self.z_of(id)?;
        self.take_at_z(z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::kurbo::Point;

    fn line_from(x: f64, y: f64) -> Shape {
        let mut path = BezPath::new();
        path.move_to(Point::new(x, y));
        path.line_to(Point::new(x + 40.0, y + 20.0));
        Shape::Path(path)
    }

    /// 末尾に1つ足す。
    fn push(document: &mut Document, x: f64, y: f64) -> ObjectId {
        let object = document.new_object(line_from(x, y), Style::default());
        let id = object.id;
        let placement = document.append_placement(object);
        document.insert_placement(&placement);
        id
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
        assert_eq!(push(&mut doc, 0.0, 0.0), ObjectId(0));
        assert_eq!(push(&mut doc, 100.0, 0.0), ObjectId(1));
        assert_eq!(doc.object_count(), 2);
    }

    #[test]
    fn 挿入すると変更済みになり保存でクリアされる() {
        let mut doc = Document::default();
        push(&mut doc, 0.0, 0.0);
        assert!(doc.is_modified());
        doc.mark_saved();
        assert!(!doc.is_modified());
    }

    #[test]
    fn z順で引ける() {
        let mut doc = Document::default();
        let first = push(&mut doc, 0.0, 0.0);
        let second = push(&mut doc, 100.0, 0.0);
        assert_eq!(doc.object_at_z(0).unwrap().id, first);
        assert_eq!(doc.object_at_z(1).unwrap().id, second);
        assert!(doc.object_at_z(2).is_none());
        assert_eq!(doc.z_of(second), Some(1));
    }

    #[test]
    fn 代表点はパスの始点() {
        let mut doc = Document::default();
        push(&mut doc, 100.0, 200.0); // (100,200)-(140,220)
        let object = doc.object_at_z(0).unwrap();
        assert_eq!(object.anchor(), Point::new(100.0, 200.0));
        // 代表点は必ず図形の上にある
        assert!(object.distance_to(object.anchor()) < 1e-6);
    }

    #[test]
    fn 線までの距離を測れる() {
        let mut doc = Document::default();
        push(&mut doc, 0.0, 0.0);
        let object = doc.object_at_z(0).unwrap();
        // 始点に重なっていれば 0
        assert!(object.distance_to(Point::ZERO) < 1e-6);
        // 線から離れた点
        assert!(object.distance_to(Point::new(0.0, 100.0)) > 50.0);
    }

    #[test]
    fn 取り出しと差し戻しで並び順が保たれる() {
        let mut doc = Document::default();
        let ids: Vec<_> = [0.0, 100.0, 200.0]
            .iter()
            .map(|&x| push(&mut doc, x, 0.0))
            .collect();

        let placement = doc.take_at_z(1).unwrap();
        assert_eq!(doc.object_count(), 2);
        assert_eq!(doc.object_at_z(1).unwrap().id, ids[2]);

        doc.insert_placement(&placement);
        assert_eq!(doc.object_at_z(1).unwrap().id, ids[1]);
        assert_eq!(doc.object_at_z(2).unwrap().id, ids[2]);
    }

    #[test]
    fn 平行移動できる() {
        let mut object = Document::default().new_object(line_from(0.0, 0.0), Style::default());
        object.translate(Vec2::new(10.0, 20.0));
        assert_eq!(object.bounding_box().x0, 10.0);
        assert_eq!(object.bounding_box().y0, 20.0);
    }
}
