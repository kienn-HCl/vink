//! ドキュメントモデル (仕様書 §3.1)。
//!
//! ルート → レイヤー → オブジェクト の階層。SVG のシーングラフに対応させてあり、
//! レイヤーは `<g>`、オブジェクトは `<path>` などに落ちる。
//!
//! §3.1 が要求する「すべての編集を Command として表現し undoツリーに積む」層は
//! [`crate::history`] にある。ここはドキュメントの形と当たり判定だけを持ち、
//! 編集はコマンド経由で入ってくる。

use std::path::PathBuf;

use vello::kurbo::{Affine, BezPath, Ellipse, Line, Point, Rect, Shape as _, Size, Vec2};
use vello::kurbo::{ParamCurve as _, ParamCurveNearest as _, PathEl, PathSeg};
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

/// 線と塗りの指定。`:stroke` `:fill` で変更する (§4.4)。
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

/// 描画されるもの (§3.1)。グループは §8 の課題として残っている。
///
/// 矩形と楕円をパスに畳まずに持つのは、SVG に `<rect>` `<ellipse>` として
/// 書き出すため。他のツールで開いたときに図形として編集できる。
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Path(BezPath),
    Rect(Rect),
    Ellipse(Ellipse),
}

impl Shape {
    /// 輪郭をパスとして得る。当たり判定や描画で形を問わず扱うために使う。
    pub fn to_path(&self) -> BezPath {
        match self {
            Shape::Path(path) => path.clone(),
            Shape::Rect(rect) => rect.to_path(PATH_TOLERANCE),
            Shape::Ellipse(ellipse) => ellipse.to_path(PATH_TOLERANCE),
        }
    }

    /// 変換を適用する。
    ///
    /// 楕円はどんなアフィン変換でも楕円のままだが、矩形は回転やせん断で
    /// 矩形でなくなる。そのときだけパスへ落とす。
    fn transformed(&self, affine: Affine) -> Shape {
        match self {
            Shape::Path(path) => {
                let mut path = path.clone();
                path.apply_affine(affine);
                Shape::Path(path)
            }
            Shape::Rect(rect) if is_axis_aligned(affine) => Shape::Rect(Rect::from_points(
                affine * rect.origin(),
                affine * Point::new(rect.x1, rect.y1),
            )),
            Shape::Rect(rect) => {
                let mut path = rect.to_path(PATH_TOLERANCE);
                path.apply_affine(affine);
                Shape::Path(path)
            }
            Shape::Ellipse(ellipse) => Shape::Ellipse(affine * *ellipse),
        }
    }
}

/// 曲線をパスへ近似するときの許容誤差。
const PATH_TOLERANCE: f64 = 0.1;

/// 軸に平行なまま (平行移動と拡大縮小だけ) の変換か。
///
/// 回転やせん断が入ると矩形は矩形でいられない。
fn is_axis_aligned(affine: Affine) -> bool {
    let [_, b, c, _, _, _] = affine.as_coeffs();
    b.abs() < 1e-9 && c.abs() < 1e-9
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
            Shape::Rect(rect) => *rect,
            Shape::Ellipse(ellipse) => ellipse.bounding_box(),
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
            // 図形の代表点は作成時の起点。矩形は角、楕円は中心 (§9)。
            Shape::Rect(rect) => rect.origin(),
            Shape::Ellipse(ellipse) => ellipse.center(),
        }
    }

    /// 点から図形までの距離。カーソル直下の判定に使う (§3.2)。
    ///
    /// 線の上に乗っているかを見たいので、塗りの内側かどうかではなく
    /// 輪郭までの距離を測る。
    pub fn distance_to(&self, point: Point) -> f64 {
        self.shape
            .to_path()
            .segments()
            .map(|segment: PathSeg| segment.nearest(point, DISTANCE_ACCURACY).distance_sq)
            .fold(f64::INFINITY, f64::min)
            .sqrt()
    }

    /// 線分から図形までの距離。通過ルールの判定に使う (§4.1)。
    pub fn distance_to_line(&self, line: Line) -> f64 {
        self.shape
            .to_path()
            .segments()
            .map(|segment| segment_to_line_distance(segment, line))
            .fold(f64::INFINITY, f64::min)
    }

    /// 図形が矩形の中に完全に収まっているか。`Ctrl-v` の判定に使う (§4.3)。
    ///
    /// 折れ線ではバウンディングボックスの包含が全頂点の包含と等しい。
    pub fn is_within(&self, rect: Rect) -> bool {
        let b = self.bounding_box();
        rect.x0 <= b.x0 && rect.y0 <= b.y0 && b.x1 <= rect.x1 && b.y1 <= rect.y1
    }

    pub fn translate(&mut self, delta: Vec2) {
        self.apply_affine(Affine::translate(delta));
    }

    pub fn apply_affine(&mut self, affine: Affine) {
        self.shape = self.shape.transformed(affine);
    }
}

/// 距離計算の許容誤差。カーソル判定はグリッド単位なので、これで十分細かい。
const DISTANCE_ACCURACY: f64 = 0.1;

/// 図形のセグメントと線分の距離。
fn segment_to_line_distance(segment: PathSeg, line: Line) -> f64 {
    match segment {
        PathSeg::Line(other) => line_to_line_distance(other, line),
        // 曲線 (§8) はまだ作れない。導入するときに専用の判定へ差し替える。
        // それまでは端点と中点で粗く見ておく。
        other => [0.0, 0.5, 1.0]
            .into_iter()
            .map(|t| line.nearest(other.eval(t), DISTANCE_ACCURACY).distance_sq)
            .fold(f64::INFINITY, f64::min)
            .sqrt(),
    }
}

/// 線分同士の最短距離。交差していれば 0。
fn line_to_line_distance(a: Line, b: Line) -> f64 {
    if lines_cross(a, b) {
        return 0.0;
    }
    // 交差しないなら、最短点はどちらかの端点にある。
    [
        a.nearest(b.p0, DISTANCE_ACCURACY).distance_sq,
        a.nearest(b.p1, DISTANCE_ACCURACY).distance_sq,
        b.nearest(a.p0, DISTANCE_ACCURACY).distance_sq,
        b.nearest(a.p1, DISTANCE_ACCURACY).distance_sq,
    ]
    .into_iter()
    .fold(f64::INFINITY, f64::min)
    .sqrt()
}

/// 2つの線分が互いをまたいでいるか。端点が触れるだけの場合は距離計算に任せる。
fn lines_cross(a: Line, b: Line) -> bool {
    let cross = |u: Vec2, v: Vec2| u.x * v.y - u.y * v.x;
    let ab = a.p1 - a.p0;
    let bb = b.p1 - b.p0;
    let d1 = cross(bb, a.p0 - b.p0);
    let d2 = cross(bb, a.p1 - b.p0);
    let d3 = cross(ab, b.p0 - a.p0);
    let d4 = cross(ab, b.p1 - a.p0);
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
}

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
    /// 変更は `:resize` (履歴に積む) から行う。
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

    /// レイヤーをまるごと差し替える。SVG の読み込みで使う。
    pub fn replace_layers(&mut self, layers: Vec<Layer>) {
        self.layers = if layers.is_empty() {
            vec![Layer::new("layer0")]
        } else {
            layers
        };
        self.active_layer = 0;
    }

    pub fn set_canvas(&mut self, size: Size) {
        self.canvas = size;
        self.modified = true;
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

    pub fn object_by_id(&self, id: ObjectId) -> Option<&Object> {
        self.objects_in_z_order().find(|object| object.id == id)
    }

    /// ID の指すオブジェクトを変形する。並び順は変えない。
    pub fn transform_object(&mut self, id: ObjectId, affine: Affine) {
        for layer in &mut self.layers {
            if let Some(object) = layer.objects.iter_mut().find(|object| object.id == id) {
                object.apply_affine(affine);
                self.modified = true;
                return;
            }
        }
    }

    /// ID の指すオブジェクトのスタイルを差し替える (§4.4 の `:fill` `:stroke`)。
    pub fn set_style(&mut self, id: ObjectId, style: Style) {
        for layer in &mut self.layers {
            if let Some(object) = layer.objects.iter_mut().find(|object| object.id == id) {
                object.style = style;
                self.modified = true;
                return;
            }
        }
    }

    /// ID の指すオブジェクトの形を差し替える。変形プレビューの取り消しに使う。
    pub fn restore_object(&mut self, source: &Object) {
        for layer in &mut self.layers {
            if let Some(object) = layer.objects.iter_mut().find(|o| o.id == source.id) {
                *object = source.clone();
                self.modified = true;
                return;
            }
        }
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
