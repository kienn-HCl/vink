//! ドキュメントモデル (仕様書 §3.1)。
//!
//! ルート → レイヤー → オブジェクト の階層。SVG のシーングラフに対応させてあり、
//! レイヤーは `<g>`、オブジェクトは `<path>` などに落ちる。
//!
//! §3.1 が要求する「すべての編集を Command として表現し undoツリーに積む」層は
//! [`crate::history`] にある。ここはドキュメントの形と当たり判定だけを持ち、
//! 編集はコマンド経由で入ってくる。

use std::path::PathBuf;

use kurbo::{Affine, BezPath, Ellipse, Line, Point, Rect, Shape as _, Size, Vec2};
use kurbo::{ParamCurve as _, ParamCurveNearest as _, PathEl, PathSeg};
use peniko::Color;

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

/// スタイルの部分的な変更 (§4.4 の `:fill` `:stroke`)。
///
/// 指定した属性だけを変え、残りは対象ごとの元の値を保つ。複数の対象に当てても、
/// 線の色だけを変えたつもりで線幅や塗りまで揃ってしまうことがない。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StylePatch {
    pub stroke: Option<Color>,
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

/// 回転を持つ矩形 (§3.1)。
///
/// 軸平行な `rect` を、その中心まわりに `rotation` ラジアン回した形。SVG では
/// `<rect>` に `transform="rotate(...)"` を添えて表す。楕円が回転を持てるのと
/// 揃えてあり、回転させても他のツールで矩形として編集できる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotatedRect {
    pub rect: Rect,
    pub rotation: f64,
}

impl RotatedRect {
    pub fn new(rect: Rect, rotation: f64) -> Self {
        Self { rect, rotation }
    }

    pub fn center(self) -> Point {
        self.rect.center()
    }

    /// 軸平行な `rect` を実際の位置へ運ぶ変換。
    pub fn affine(self) -> Affine {
        Affine::rotate_about(self.rotation, self.center())
    }

    /// 4つの角。回転を適用した実際の位置で返す。
    pub fn corners(self) -> [Point; 4] {
        let affine = self.affine();
        let r = self.rect;
        [
            affine * Point::new(r.x0, r.y0),
            affine * Point::new(r.x1, r.y0),
            affine * Point::new(r.x1, r.y1),
            affine * Point::new(r.x0, r.y1),
        ]
    }

    pub fn bounding_box(self) -> Rect {
        let corners = self.corners();
        corners
            .iter()
            .skip(1)
            .fold(Rect::from_points(corners[0], corners[0]), |acc, p| {
                acc.union_pt(*p)
            })
    }

    pub fn to_path(self) -> BezPath {
        let mut path = self.rect.to_path(PATH_TOLERANCE);
        path.apply_affine(self.affine());
        path
    }

    /// 変換を適用する。矩形でいられなくなったら `None`。
    ///
    /// 一般のアフィン変換をかけると矩形は平行四辺形になる。「回転 + 軸ごとの拡大」に
    /// 分解できるあいだだけ矩形のまま保てる。分解できるのは、自分の回転と変換の
    /// 線形部を合成した行列の2つの列が直交しているとき。せん断が入ると直交しなくなる。
    ///
    /// 鏡映 (負の倍率) は矩形のまま保てる。矩形は自分の横軸で折り返しても同じ形なので、
    /// 縦の列の向きだけが逆になった行列も「回転 + 正の幅と高さ」で表せる。回転は横の列の
    /// 向きから、幅と高さは2つの列の長さから決まるので、縦の列の向きは結果に効かない。
    ///
    /// 回転角は (-90°, 90°] に収める ([`normalize_half_turn`])。回していない矩形を左右に
    /// 反転すると横の列が逆を向き、そのままでは 180° の回転が付く。見た目は同じなのに
    /// SVG に `rotate(180 ...)` が出て、代表点 (回転を適用した左上の角) も反対の角へ移る。
    /// 収めておけば、反転した軸平行な矩形は軸平行な矩形のままで、代表点も見た目の左上になる。
    pub fn transformed(self, affine: Affine) -> Option<Self> {
        let [a, b, c, d, _, _] = affine.as_coeffs();
        let (sin, cos) = self.rotation.sin_cos();
        // 線形部 [[a, c], [b, d]] に自分の回転を合成した行列の列。
        let col0 = Vec2::new(a * cos + c * sin, b * cos + d * sin);
        let col1 = Vec2::new(-a * sin + c * cos, -b * sin + d * cos);
        let (len0, len1) = (col0.hypot(), col1.hypot());
        if len0 < 1e-12 || len1 < 1e-12 {
            return None;
        }
        if (col0.dot(col1) / (len0 * len1)).abs() > 1e-9 {
            return None;
        }
        let size = Size::new(self.rect.width() * len0, self.rect.height() * len1);
        Some(Self {
            rect: Rect::from_center_size(affine * self.center(), size),
            rotation: normalize_half_turn(col0.y.atan2(col0.x)),
        })
    }
}

/// 回転角 (ラジアン、`atan2` の値域) を (-90°, 90°] に収める。
///
/// 矩形も楕円も中心まわりに 180° 回すと同じ形になるので、半回転ぶん足し引きしても形は
/// 変わらない。ちょうど ±90° は計算誤差でどちらにも転ぶので、わずかに +90° 側へ寄せて
/// 同じ形が同じ値になるようにする。
fn normalize_half_turn(angle: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, PI};
    const EPSILON: f64 = 1e-9;
    if angle > FRAC_PI_2 + EPSILON {
        angle - PI
    } else if angle <= -FRAC_PI_2 + EPSILON {
        angle + PI
    } else {
        angle
    }
}

/// 描画されるもの (§3.1)。グループは §8 の課題として残っている。
///
/// 矩形と楕円をパスに畳まずに持つのは、SVG に `<rect>` `<ellipse>` として
/// 書き出すため。他のツールで開いたときに図形として編集できる。
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Path(BezPath),
    Rect(RotatedRect),
    Ellipse(Ellipse),
}

impl Shape {
    /// 回転を持たない矩形。作図と読み込みはここから始まる。
    pub fn rect(rect: Rect) -> Self {
        Shape::Rect(RotatedRect::new(rect, 0.0))
    }

    /// 輪郭をパスとして得る。当たり判定や描画で形を問わず扱うために使う。
    pub fn to_path(&self) -> BezPath {
        match self {
            Shape::Path(path) => path.clone(),
            Shape::Rect(rect) => rect.to_path(),
            Shape::Ellipse(ellipse) => ellipse.to_path(PATH_TOLERANCE),
        }
    }

    /// 変換を適用する。
    ///
    /// 楕円はどんなアフィン変換でも楕円のままだが、矩形はせん断が入ると
    /// 平行四辺形になる。そのときだけパスへ落とす。
    fn transformed(&self, affine: Affine) -> Shape {
        match self {
            Shape::Path(path) => {
                let mut path = path.clone();
                path.apply_affine(affine);
                Shape::Path(path)
            }
            Shape::Rect(rect) => match rect.transformed(affine) {
                Some(rotated) => Shape::Rect(rotated),
                None => {
                    let mut path = rect.to_path();
                    path.apply_affine(affine);
                    Shape::Path(path)
                }
            },
            Shape::Ellipse(ellipse) => {
                let transformed = affine * *ellipse;
                // 鏡映を含むと、内部の行列が裏返ったまま残る。形は同じ楕円なので、
                // 中心・半径・回転から組み直して、読み込んだ楕円と同じ持ち方に揃える。
                if affine.determinant() < 0.0 {
                    let (radii, rotation) = transformed.radii_and_rotation();
                    Shape::Ellipse(Ellipse::new(transformed.center(), radii, rotation))
                } else {
                    Shape::Ellipse(transformed)
                }
            }
        }
    }
}

/// 曲線をパスへ近似するときの許容誤差。
const PATH_TOLERANCE: f64 = 0.1;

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
            Shape::Rect(rect) => rect.bounding_box(),
            Shape::Ellipse(ellipse) => ellipse.bounding_box(),
        }
    }

    /// モーションの飛び先であり、ペーストの持ち手にもなる代表点 (§4.1)。
    ///
    /// 輪郭パスの始点を採る。中心だと図形から離れた位置に落ちてしまい、`w` で飛んだ先で
    /// `dd` や変形が「カーソル直下に何もない」で空振りする。輪郭の始点なら必ず図形の
    /// 上にある。矩形では `R` を押した角と一致し、楕円は右端 (中心 + 横半径) になる。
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
            // 矩形と楕円は式で出す。輪郭のパスを組み立てて先頭の1点だけ読むと、
            // ヒントジャンプのように全オブジェクト分計算する場面で効いてくる (§9)。
            // 値が輪郭パスの始点と一致することはテストで押さえてある。
            Shape::Rect(rect) => rect.affine() * rect.rect.origin(),
            Shape::Ellipse(ellipse) => {
                let (radii, rotation) = ellipse.radii_and_rotation();
                let (sin, cos) = rotation.sin_cos();
                ellipse.center() + Vec2::new(radii.x * cos, radii.x * sin)
            }
        }
    }

    /// 注目点 (§4.1 の `F`)。図形どうしを繋ぐときに狙う点で、キャンバス座標で返す。
    ///
    /// - パス: 各頂点と各線分の中点。頂点を先に並べる (ヒントのラベルは先頭ほど打ちやすい
    ///   文字になり、繋ぐ先は中点より端点のほうが多いため)。閉じたパスの閉じる辺も数える
    /// - 矩形: 4つの角、4辺の中点、中心。回転した矩形では回転後の位置
    /// - 楕円: 四分点4つ (自分の軸の右・下・左・上) と中心。回転した楕円では回転後の位置
    ///
    /// 格子からは外れうる。丸めるのは呼び出し側の仕事ではない (着地は丸めない、§3.2)。
    pub fn snap_points(&self) -> Vec<Point> {
        match &self.shape {
            Shape::Path(path) => {
                let mut vertices: Vec<Point> = Vec::new();
                let mut midpoints = Vec::new();
                for segment in path.segments() {
                    let (start, end) = (segment.start(), segment.end());
                    for point in [start, end] {
                        if !vertices.contains(&point) {
                            vertices.push(point);
                        }
                    }
                    if start != end {
                        midpoints.push(segment.eval(0.5));
                    }
                }
                vertices.extend(midpoints);
                vertices
            }
            Shape::Rect(rect) => {
                let corners = rect.corners();
                let mut points = corners.to_vec();
                for i in 0..4 {
                    points.push(corners[i].midpoint(corners[(i + 1) % 4]));
                }
                points.push(rect.center());
                points
            }
            Shape::Ellipse(ellipse) => {
                let (radii, rotation) = ellipse.radii_and_rotation();
                let center = ellipse.center();
                let rotate = Affine::rotate(rotation);
                [
                    Vec2::new(radii.x, 0.0),
                    Vec2::new(0.0, radii.y),
                    Vec2::new(-radii.x, 0.0),
                    Vec2::new(0.0, -radii.y),
                ]
                .into_iter()
                .map(|offset| center + (rotate * offset.to_point()).to_vec2())
                .chain([center])
                .collect()
            }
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

/// 同じ親の中での並び替えで、1つのオブジェクトがどこからどこへ移ったか
/// (§4.1 の `>` `<`)。
///
/// 動いたものそれぞれについて、移動前と移動後の位置を持つ。動かなかったものの相対順は
/// 変わらないので、動いたものを抜いてから行き先の昇順に差し込めば移動後の並びに、
/// 移動前の位置へ差し込めば元の並びに戻る ([`crate::history::CommandKind::Reorder`])。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reposition {
    pub id: ObjectId,
    /// 並び替えの起きた親。今はレイヤーの番号で、レイヤーをまたいでは動かさない。
    /// M11 でドキュメントが木になったらグループを指す。
    pub parent: usize,
    pub from: usize,
    pub to: usize,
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
    ///
    /// 未保存かどうかはドキュメントではなく履歴が知っている (保存した時点のノードと
    /// 現在位置の比較 / [`crate::history::History::is_modified`])。
    pub file: Option<PathBuf>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            canvas: DEFAULT_CANVAS,
            layers: vec![Layer::new("layer0")],
            active_layer: 0,
            next_id: 0,
            file: None,
        }
    }
}

impl Document {
    pub fn layers(&self) -> &[Layer] {
        &self.layers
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

    /// 同じ ID のオブジェクトを丸ごと差し替える。並び順は変えない。
    ///
    /// 変形とスタイルの変更はこれで行う (履歴の `Replace`)。
    pub fn replace_object(&mut self, source: &Object) {
        for layer in &mut self.layers {
            if let Some(object) = layer.objects.iter_mut().find(|o| o.id == source.id) {
                *object = source.clone();
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Point;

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
    }

    #[test]
    fn idは生成順に振られる() {
        let mut doc = Document::default();
        assert_eq!(push(&mut doc, 0.0, 0.0), ObjectId(0));
        assert_eq!(push(&mut doc, 100.0, 0.0), ObjectId(1));
        assert_eq!(doc.object_count(), 2);
    }

    #[test]
    fn 差し替えは並び順を保つ() {
        let mut doc = Document::default();
        let ids: Vec<_> = [0.0, 100.0, 200.0]
            .iter()
            .map(|&x| push(&mut doc, x, 0.0))
            .collect();
        let mut changed = doc.object_by_id(ids[1]).unwrap().clone();
        changed.translate(Vec2::new(0.0, 50.0));
        doc.replace_object(&changed);
        assert_eq!(doc.object_at_z(1).unwrap().id, ids[1]);
        assert_eq!(doc.object_at_z(1).unwrap().bounding_box().y0, 50.0);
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

#[cfg(test)]
mod rotated_rect_tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn rect() -> RotatedRect {
        RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.0)
    }

    #[test]
    fn 回転しても矩形のまま保つ() {
        let r = rect();
        let turned = r
            .transformed(Affine::rotate_about(0.5, r.center()))
            .expect("回転では降格しない");
        assert!((turned.rotation - 0.5).abs() < 1e-9);
        assert!((turned.rect.width() - 80.0).abs() < 1e-9);
        assert!((turned.rect.height() - 40.0).abs() < 1e-9);
        assert!((turned.center() - r.center()).hypot() < 1e-9);
    }

    #[test]
    fn 回転を重ねると角度が積み上がる() {
        let mut r = rect();
        for _ in 0..3 {
            r = r
                .transformed(Affine::rotate_about(0.2, r.center()))
                .expect("回転では降格しない");
        }
        assert!((r.rotation - 0.6).abs() < 1e-9);
    }

    #[test]
    fn 回転したあとの拡大も矩形のまま保つ() {
        // 傾いた軸に沿った拡大なので、幅と高さで吸収できる。
        let r = rect().transformed(Affine::rotate(0.4)).unwrap();
        let scaled = r
            .transformed(Affine::scale(2.0))
            .expect("均等な拡大では降格しない");
        assert!((scaled.rect.width() - 160.0).abs() < 1e-9);
        assert!((scaled.rect.height() - 80.0).abs() < 1e-9);
        assert!((scaled.rotation - 0.4).abs() < 1e-9);
    }

    #[test]
    fn 鏡映しても矩形のまま保つ() {
        for rotation in [0.0_f64, 0.5, -1.2] {
            let r = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), rotation);
            let flip = Affine::translate(r.center().to_vec2())
                * Affine::scale_non_uniform(-1.0, 1.0)
                * Affine::translate(-r.center().to_vec2());
            let flipped = r.transformed(flip).expect("鏡映では降格しない");
            // 角の集合が、元の角を鏡に映したものと一致する。
            let mut expected: Vec<Point> = r.corners().iter().map(|&p| flip * p).collect();
            let mut actual = flipped.corners().to_vec();
            let key = |p: &Point| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
            expected.sort_by_key(key);
            actual.sort_by_key(key);
            for (a, e) in actual.iter().zip(&expected) {
                assert!((*a - *e).hypot() < 1e-9, "rot={rotation}: {a:?} / {e:?}");
            }
            assert!(flipped.rect.width() > 0.0 && flipped.rect.height() > 0.0);
        }
    }

    #[test]
    fn 回していない矩形を反転しても回転は付かない() {
        let r = rect();
        let about_center = |sx: f64, sy: f64| {
            Affine::translate(r.center().to_vec2())
                * Affine::scale_non_uniform(sx, sy)
                * Affine::translate(-r.center().to_vec2())
        };
        // 左右、上下、両方 (= 180° 回転)。どれも元と同じ場所に同じ矩形ができる。
        for (sx, sy) in [(-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let flipped = r.transformed(about_center(sx, sy)).unwrap();
            assert!(flipped.rotation.abs() < 1e-12, "({sx},{sy}): {flipped:?}");
            assert!((flipped.rect.x0 - r.rect.x0).abs() < 1e-9, "{flipped:?}");
            assert!((flipped.rect.y0 - r.rect.y0).abs() < 1e-9, "{flipped:?}");
            assert!((flipped.rect.width() - r.rect.width()).abs() < 1e-9);
            assert!((flipped.rect.height() - r.rect.height()).abs() < 1e-9);
        }
    }

    #[test]
    fn 反転した矩形の回転は逆向きの角度になる() {
        // 鏡映した矩形は「回転の向きを逆にした同じ矩形」。半回転ぶんずれた表し方にしない。
        for rotation in [0.5_f64, -1.2, 1.4] {
            let r = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), rotation);
            let flip = Affine::translate(r.center().to_vec2())
                * Affine::scale_non_uniform(-1.0, 1.0)
                * Affine::translate(-r.center().to_vec2());
            let flipped = r.transformed(flip).unwrap();
            assert!((flipped.rotation + rotation).abs() < 1e-9, "{flipped:?}");
            assert!((flipped.rect.x0 - r.rect.x0).abs() < 1e-9);
            assert!((flipped.rect.y0 - r.rect.y0).abs() < 1e-9);
        }
    }

    #[test]
    fn 回転角は半回転の範囲に収まる() {
        let r = rect();
        for degrees in [
            -270.0_f64, -180.0, -135.0, -90.0, 0.0, 90.0, 135.0, 180.0, 270.0,
        ] {
            let turned = r
                .transformed(Affine::rotate_about(degrees.to_radians(), r.center()))
                .unwrap();
            let rotation = turned.rotation.to_degrees();
            assert!(
                rotation > -90.0 && rotation <= 90.0 + 1e-6,
                "{degrees}: {rotation}"
            );
            // 収めても形は同じ
            let expected = RotatedRect::new(r.rect, degrees.to_radians());
            let key = |p: &Point| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
            let (mut a, mut b) = (turned.corners().to_vec(), expected.corners().to_vec());
            a.sort_by_key(key);
            b.sort_by_key(key);
            for (p, q) in a.iter().zip(&b) {
                assert!((*p - *q).hypot() < 1e-6, "{degrees}: {p:?} / {q:?}");
            }
        }
        // ちょうど ±90° は同じ値になる
        let plus = r.transformed(Affine::rotate_about(FRAC_PI_2, r.center()));
        let minus = r.transformed(Affine::rotate_about(-FRAC_PI_2, r.center()));
        assert!((plus.unwrap().rotation - minus.unwrap().rotation).abs() < 1e-6);
    }

    #[test]
    fn せん断が入ると降格する() {
        let sheared = Affine::new([1.0, 0.0, 0.5, 1.0, 0.0, 0.0]);
        assert!(rect().transformed(sheared).is_none());
    }

    #[test]
    fn 回転した矩形の外接矩形は角から求める() {
        let r = RotatedRect::new(
            Rect::new(-10.0, -5.0, 10.0, 5.0),
            std::f64::consts::FRAC_PI_2,
        );
        // 90度回すと縦横が入れ替わる。
        let b = r.bounding_box();
        assert!((b.width() - 10.0).abs() < 1e-9, "幅 {}", b.width());
        assert!((b.height() - 20.0).abs() < 1e-9, "高さ {}", b.height());
    }

    #[test]
    fn 輪郭パスは外接矩形と一致する() {
        for rotation in [0.0_f64, 0.3, 1.2, -0.8] {
            let r = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), rotation);
            let from_path = r.to_path().bounding_box();
            let direct = r.bounding_box();
            assert!(
                (from_path.x0 - direct.x0).abs() < 1e-9
                    && (from_path.y0 - direct.y0).abs() < 1e-9
                    && (from_path.x1 - direct.x1).abs() < 1e-9
                    && (from_path.y1 - direct.y1).abs() < 1e-9,
                "rot={rotation}: パス経由 {from_path:?} / 直接 {direct:?}"
            );
        }
    }
}

#[cfg(test)]
mod anchor_tests {
    use super::*;

    /// 式で出した代表点が、輪郭パスの始点と一致すること。
    ///
    /// 図形の種類や回転を足したときに式が合わなくなっても、ここで気付ける。
    fn assert_matches_path_start(shape: Shape) {
        let object = Object {
            id: ObjectId(0),
            shape: shape.clone(),
            style: Style::default(),
        };
        let Some(PathEl::MoveTo(start)) = shape.to_path().elements().first().copied() else {
            panic!("輪郭パスが MoveTo で始まっていない: {shape:?}");
        };
        let anchor = object.anchor();
        assert!(
            (anchor - start).hypot() < 1e-9,
            "{shape:?}: 式 {anchor:?} / パスの始点 {start:?}"
        );
        // 代表点は必ず輪郭の上にある。ここが崩れると `w` の着地先で編集が空振りする。
        assert!(
            object.distance_to(anchor) < 1e-6,
            "{shape:?}: 輪郭から離れている"
        );
    }

    #[test]
    fn 矩形の代表点は輪郭パスの始点と一致する() {
        for rotation in [0.0_f64, 0.3, 1.2, -0.8, std::f64::consts::PI] {
            assert_matches_path_start(Shape::Rect(RotatedRect::new(
                Rect::new(80.0, 80.0, 160.0, 120.0),
                rotation,
            )));
        }
    }

    #[test]
    fn 楕円の代表点は輪郭パスの始点と一致する() {
        for rotation in [0.0_f64, 0.3, 1.2, -0.8, std::f64::consts::PI] {
            assert_matches_path_start(Shape::Ellipse(Ellipse::new(
                Point::new(544.0, 344.0),
                Vec2::new(48.0, 32.0),
                rotation,
            )));
        }
    }

    #[test]
    fn パスの代表点は最初の頂点() {
        let mut path = BezPath::new();
        path.move_to(Point::new(8.0, 16.0));
        path.line_to(Point::new(24.0, 16.0));
        assert_matches_path_start(Shape::Path(path));
    }
}

#[cfg(test)]
mod snap_point_tests {
    use super::*;

    fn object(shape: Shape) -> Object {
        Object {
            id: ObjectId(0),
            shape,
            style: Style::default(),
        }
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-9
    }

    #[test]
    fn パスは頂点のあとに各線分の中点() {
        let mut path = BezPath::new();
        path.move_to(Point::new(0.0, 0.0));
        path.line_to(Point::new(16.0, 0.0));
        path.line_to(Point::new(16.0, 8.0));
        assert_eq!(
            object(Shape::Path(path)).snap_points(),
            vec![
                Point::new(0.0, 0.0),
                Point::new(16.0, 0.0),
                Point::new(16.0, 8.0),
                Point::new(8.0, 0.0),
                Point::new(16.0, 4.0),
            ]
        );
    }

    #[test]
    fn 閉じたパスは閉じる辺の中点も数え始点を重ねない() {
        let mut path = BezPath::new();
        path.move_to(Point::new(0.0, 0.0));
        path.line_to(Point::new(16.0, 0.0));
        path.line_to(Point::new(16.0, 16.0));
        path.close_path();
        let points = object(Shape::Path(path)).snap_points();
        assert_eq!(points.len(), 6, "{points:?}");
        assert!(points.contains(&Point::new(8.0, 8.0)), "閉じる辺の中点");
    }

    #[test]
    fn 矩形は角と辺の中点と中心() {
        let points = object(Shape::rect(Rect::new(0.0, 0.0, 32.0, 16.0))).snap_points();
        assert_eq!(
            points,
            vec![
                Point::new(0.0, 0.0),
                Point::new(32.0, 0.0),
                Point::new(32.0, 16.0),
                Point::new(0.0, 16.0),
                Point::new(16.0, 0.0),
                Point::new(32.0, 8.0),
                Point::new(16.0, 16.0),
                Point::new(0.0, 8.0),
                Point::new(16.0, 8.0),
            ]
        );
    }

    #[test]
    fn 回転した矩形の注目点は回転後の位置() {
        let rect = RotatedRect::new(Rect::new(0.0, 0.0, 32.0, 16.0), 0.5);
        let object = object(Shape::Rect(rect));
        let points = object.snap_points();
        for (point, expected) in points.iter().zip(rect.corners()) {
            assert!(close(*point, expected));
        }
        // 角と辺の中点は輪郭の上、中心は回しても動かない
        for point in &points[..8] {
            assert!(object.distance_to(*point) < 1e-6, "{point:?}");
        }
        assert!(close(points[8], Point::new(16.0, 8.0)));
    }

    #[test]
    fn 楕円は四分点と中心で回転に追従する() {
        for rotation in [0.0_f64, 0.4, -1.1] {
            let ellipse = Ellipse::new(Point::new(100.0, 80.0), Vec2::new(40.0, 24.0), rotation);
            let object = object(Shape::Ellipse(ellipse));
            let points = object.snap_points();
            assert_eq!(points.len(), 5);
            for point in &points[..4] {
                assert!(object.distance_to(*point) < 0.2, "{rotation}: {point:?}");
            }
            assert!(close(points[4], Point::new(100.0, 80.0)));
            // 右の四分点は代表点と同じ (どちらも自分の軸の右端)
            assert!(close(points[0], object.anchor()), "{rotation}");
            // 右と左、下と上は中心について対称
            assert!(close(points[0].midpoint(points[2]), points[4]));
            assert!(close(points[1].midpoint(points[3]), points[4]));
        }
        // 回さなければ下は y が大きい側 (画面の下)
        let flat = object(Shape::Ellipse(Ellipse::new(
            Point::new(100.0, 80.0),
            Vec2::new(40.0, 24.0),
            0.0,
        )));
        assert!(close(flat.snap_points()[1], Point::new(100.0, 104.0)));
    }
}
