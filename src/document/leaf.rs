//! 木の葉をキャンバス座標で読む窓口 [`Leaf`] と、z順に辿る [`Leaves`]。

use kurbo::{Affine, Point, Rect, Vec2};

use super::{Group, Node, Object, ObjectId, Rigid};

/// 葉の座標系からキャンバス座標への剛体変換。`canvas = R(θ)·local + offset`。
///
/// 葉を辿るたびに持ち回るので、アフィン変換 (6値) と逆変換を2つ抱えるより小さく、
/// 三角関数を引き直さずに済む形 (cos, sin, 平行移動) で持つ。逆変換は回転の転置なので
/// 別に持たなくてよい。恒等変換では掛け算の結果がちょうど元の値になる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct World {
    cos: f64,
    sin: f64,
    offset: Vec2,
    /// 恒等変換か。グループを使わない文書ではすべての葉がこれで、打鍵ごとに全部の葉を
    /// 見る当たり判定から掛け算を省く。
    identity: bool,
}

impl World {
    pub(super) const IDENTITY: Self = Self {
        cos: 1.0,
        sin: 0.0,
        offset: Vec2::ZERO,
        identity: true,
    };

    /// 剛体のアフィン変換から。木の中の変換はどこでも剛体なので、係数をそのまま読める。
    pub(super) fn from_affine(affine: Affine) -> Self {
        if affine == Affine::IDENTITY {
            return Self::IDENTITY;
        }
        let [cos, sin, _, _, x, y] = affine.as_coeffs();
        Self {
            cos,
            sin,
            offset: Vec2::new(x, y),
            identity: false,
        }
    }

    fn affine(self) -> Affine {
        Affine::new([
            self.cos,
            self.sin,
            -self.sin,
            self.cos,
            self.offset.x,
            self.offset.y,
        ])
    }

    /// 内側にグループの変換を重ねる。
    fn then(self, rigid: Rigid) -> Self {
        if rigid.is_identity() {
            return self;
        }
        let (sin, cos) = rigid.angle.sin_cos();
        Self {
            cos: self.cos * cos - self.sin * sin,
            sin: self.sin * cos + self.cos * sin,
            offset: self.offset + self.rotate(rigid.offset),
            identity: false,
        }
    }

    fn rotate(self, v: Vec2) -> Vec2 {
        Vec2::new(
            self.cos * v.x - self.sin * v.y,
            self.sin * v.x + self.cos * v.y,
        )
    }

    fn apply(self, local: Point) -> Point {
        if self.identity {
            return local;
        }
        (self.rotate(local.to_vec2()) + self.offset).to_point()
    }

    /// 誤差の範囲で恒等変換か。束ねるときに、焼き込むまでもないものを見分ける。
    pub(super) fn is_near_identity(self) -> bool {
        self.identity
            || ((self.cos - 1.0).abs() < 1e-12
                && self.sin.abs() < 1e-12
                && self.offset.hypot() < 1e-9)
    }

    fn apply_inverse(self, canvas: Point) -> Point {
        if self.identity {
            return canvas;
        }
        let d = canvas.to_vec2() - self.offset;
        Point::new(
            self.cos * d.x + self.sin * d.y,
            -self.sin * d.x + self.cos * d.y,
        )
    }
}

/// 木の中の葉を1つ、キャンバス座標への変換と一緒に読んだもの。
///
/// 幾何を返すメソッドはすべてキャンバス座標で受けて返す。`object` の幾何は自分の座標系
/// (親のグループの内側) なので、直接読むときは [`Leaf::to_local`] で揃えてから使う。
#[derive(Debug, Clone, Copy)]
pub struct Leaf<'a> {
    pub object: &'a Object,
    /// 自分が入っているレイヤー。`:set focus` が今のレイヤーかどうかを見る (§4.4)。
    pub(super) layer: Option<ObjectId>,
    /// 自分の座標系からキャンバス座標への変換。祖先のグループの変換を重ねたもの。
    /// 同じグループの子は同じ値を共有し、グループに入るときに1回だけ求める (§9)。
    pub(super) world: World,
}

impl<'a> Leaf<'a> {
    pub fn id(&self) -> ObjectId {
        self.object.id
    }

    /// 自分が入っているレイヤー。
    pub fn layer(&self) -> Option<ObjectId> {
        self.layer
    }

    /// 自分の座標系からキャンバス座標への変換。
    pub fn world(&self) -> Affine {
        self.world.affine()
    }

    /// 祖先のグループがどれも変換を持たない (自分の座標系がキャンバス座標と同じ)。
    pub fn is_untransformed(&self) -> bool {
        self.world.identity
    }

    /// キャンバス座標の点を、このオブジェクトの座標系へ移す。
    ///
    /// 変換は剛体なので距離を変えない。当たり判定の許容半径も外接矩形による粗い判定も、
    /// 移した先でそのまま使える (§9)。
    pub fn to_local(self, canvas: Point) -> Point {
        self.world.apply_inverse(canvas)
    }

    /// 代表点 (§4.1)。キャンバス座標。
    pub fn anchor(&self) -> Point {
        self.world.apply(self.object.anchor())
    }

    /// 末尾 (§4.1 の `e`)。キャンバス座標。
    pub fn end_point(&self) -> Point {
        self.world.apply(self.object.end_point())
    }

    /// 注目点 (§4.1 の `F`)。キャンバス座標。
    pub fn snap_points(&self) -> Vec<Point> {
        let mut points = self.object.snap_points();
        if !self.is_untransformed() {
            for point in &mut points {
                *point = self.world.apply(*point);
            }
        }
        points
    }

    /// キャンバス座標の外接矩形。
    pub fn bounding_box(&self) -> Rect {
        if self.is_untransformed() {
            self.object.bounding_box()
        } else {
            self.object.shape.transformed(self.world()).bounding_box()
        }
    }

    /// キャンバス座標の矩形に完全に収まっているか (§4.3 の `<C-v>`)。
    ///
    /// 折れ線ではバウンディングボックスの包含が全頂点の包含と等しい。
    pub fn is_within(&self, rect: Rect) -> bool {
        let b = self.bounding_box();
        rect.x0 <= b.x0 && rect.y0 <= b.y0 && b.x1 <= rect.x1 && b.y1 <= rect.y1
    }
}

/// 葉を深さ優先の前順に辿る ([`super::Document::leaves`])。この順が z順 (§3.1)。
///
/// いま辿っている階層 (`nodes` と `world`) はスタックの外に置く。グループを使わない文書では
/// スタックに一度も触れず、確保もしない。
pub struct Leaves<'a> {
    pub(super) nodes: std::slice::Iter<'a, Node>,
    pub(super) world: World,
    /// 入ったグループの外側の、続きと変換。
    pub(super) outer: Vec<(std::slice::Iter<'a, Node>, World)>,
    /// 辿らないレイヤー。根から辿るときだけ効く。
    pub(super) skip: LayerSkip,
    /// いま辿っているレイヤー。根から辿るときはレイヤーに入るたびに変わる。
    pub(super) layer: Option<ObjectId>,
    /// 根から辿っているか (根の直下に入ったらそれがレイヤー)。
    pub(super) from_root: bool,
}

/// 葉を辿るときに飛ばすレイヤー (§4.4 の `:layerhide` `:layerlock`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LayerSkip {
    /// 飛ばさない。根以外から辿るとき (その節の下は全部見る)。
    Nothing,
    /// 隠したレイヤーを飛ばす。描画が辿る。
    Hidden,
    /// 隠したレイヤーとロックしたレイヤーを飛ばす。モーションや当たり判定が辿る。
    HiddenOrLocked,
}

impl LayerSkip {
    fn skips(self, layer: &Group) -> bool {
        match self {
            Self::Nothing => false,
            Self::Hidden => layer.hidden,
            Self::HiddenOrLocked => layer.hidden || layer.locked,
        }
    }
}

impl<'a> Leaves<'a> {
    /// グループに入る。まれな枝なので、葉を返す本筋から外に出しておく。
    #[cold]
    fn enter(&mut self, group: &'a Group) {
        // 根の直下 (レイヤー) だけを見る。グループを使わない文書でも、ここはレイヤーごとに1回。
        if self.outer.is_empty() && self.from_root {
            if self.skip.skips(group) {
                return;
            }
            self.layer = Some(group.id);
        }
        let inner = self.world.then(group.transform);
        let rest = std::mem::replace(&mut self.nodes, group.children.iter());
        self.outer.push((rest, self.world));
        self.world = inner;
    }

    /// グループを出て外側の続きへ戻る。外側が無ければ (辿り終えたら) `false`。
    #[cold]
    fn leave(&mut self) -> bool {
        match self.outer.pop() {
            Some((nodes, world)) => {
                self.nodes = nodes;
                self.world = world;
                true
            }
            None => false,
        }
    }
}

impl<'a> Iterator for Leaves<'a> {
    type Item = Leaf<'a>;

    #[inline]
    fn next(&mut self) -> Option<Leaf<'a>> {
        loop {
            match self.nodes.next() {
                Some(Node::Object(object)) => {
                    return Some(Leaf {
                        object,
                        layer: self.layer,
                        world: self.world,
                    });
                }
                Some(Node::Group(group)) => self.enter(group),
                None => {
                    if !self.leave() {
                        return None;
                    }
                }
            }
        }
    }
}
