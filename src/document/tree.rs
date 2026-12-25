//! 木の節 (§3.1): グループと、その剛体変換。

use kurbo::{Affine, Point, Vec2};

use super::{Object, ObjectId};

/// グループの変換。原点まわりに `angle` ラジアン回してから `offset` だけ平行移動する (§9)。
///
/// 拡大縮小とせん断は持たない。持つと線の太さが記録した値と画面で食い違い、当たり判定で
/// 距離が保たれなくなる。剛体変換どうしの合成と逆は剛体変換なので、木のどの深さでも
/// キャンバス座標への変換は剛体のまま。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rigid {
    pub angle: f64,
    pub offset: Vec2,
}

impl Rigid {
    pub const IDENTITY: Self = Self {
        angle: 0.0,
        offset: Vec2::ZERO,
    };

    pub fn is_identity(self) -> bool {
        self == Self::IDENTITY
    }

    /// 同じ変換をアフィン変換で。SVG の `translate(..) rotate(..)` と同じ順。
    pub fn affine(self) -> Affine {
        if self.angle == 0.0 {
            Affine::translate(self.offset)
        } else {
            Affine::translate(self.offset) * Affine::rotate(self.angle)
        }
    }

    /// 一般のアフィン変換を、剛体の部分と残りに分ける (`affine = rigid.affine() * rest`)。
    ///
    /// 回転は横軸の像の向きから決める。残りは平行移動を持たず、横軸を正の横軸へ送る
    /// (拡大縮小・せん断・鏡映だけが残る)。剛体変換を渡せば残りは恒等変換になる。
    /// 誤差で恒等変換からわずかにずれたものは恒等変換に揃える。子へ焼き込むかどうかを
    /// 恒等変換との比較で決めるので、回すたびに子の座標が揺れないようにするため。
    pub fn split(affine: Affine) -> (Self, Affine) {
        let [a, b, _, _, e, f] = affine.as_coeffs();
        let angle = if a == 0.0 && b == 0.0 {
            0.0
        } else {
            b.atan2(a)
        };
        let rigid = Self {
            angle,
            offset: Vec2::new(e, f),
        };
        let rest = rigid.affine().inverse() * affine;
        let near_identity = rest
            .as_coeffs()
            .iter()
            .zip(Affine::IDENTITY.as_coeffs())
            .all(|(x, y)| (x - y).abs() < 1e-12);
        (
            rigid,
            if near_identity {
                Affine::IDENTITY
            } else {
                rest
            },
        )
    }
}

/// 親の座標系の変換 `world` に、グループの変換を重ねる。恒等なら掛けない。
pub(super) fn compose(world: Affine, rigid: Rigid) -> Affine {
    if rigid.is_identity() {
        world
    } else {
        world * rigid.affine()
    }
}

/// グループ (§3.1)。レイヤーもこの型で、ルートの直下にあるものがレイヤーになる。
#[derive(Debug, Clone)]
pub struct Group {
    /// オブジェクトと同じ通し番号から振る。居場所 ([`super::Placement`]) の親を指すのに使う。
    pub id: ObjectId,
    /// レイヤーの名前。SVG の `<g id=...>` になる。名前の無いグループもある。
    pub name: Option<String>,
    /// 子の座標系から親の座標系への変換。
    pub transform: Rigid,
    /// 子。並び順が z順 (後ろほど上)。
    pub children: Vec<Node>,
    /// 隠しているか (§4.4 の `:layerhide`)。レイヤーだけが使う。隠したレイヤーは描かず、
    /// モーション・ヒント・選択・オペレータからも見えない。
    pub hidden: bool,
    /// ロックしているか (§4.4 の `:layerlock`)。レイヤーだけが使う。描くが、モーション・
    /// ヒント・選択・オペレータからは見えない。
    pub locked: bool,
}

impl Group {
    /// 末尾に子を足す。読み込みとテストで木を組み立てるのに使う。
    pub fn push(&mut self, node: impl Into<Node>) {
        self.children.push(node.into());
    }

    /// `id` の居場所 (親、親の中の位置、親の座標系の変換)。`world` はこのグループの
    /// 子の座標系からキャンバス座標への変換。
    pub(super) fn locate(&self, id: ObjectId, world: Affine) -> Option<(&Group, usize, Affine)> {
        if let Some(index) = self.children.iter().position(|c| c.id() == id) {
            return Some((self, index, world));
        }
        self.children.iter().find_map(|child| match child {
            Node::Group(group) => group.locate(id, compose(world, group.transform)),
            Node::Object(_) => None,
        })
    }

    pub(super) fn locate_mut(&mut self, id: ObjectId) -> Option<(&mut Group, usize)> {
        if let Some(index) = self.children.iter().position(|c| c.id() == id) {
            return Some((self, index));
        }
        self.children.iter_mut().find_map(|child| match child {
            Node::Group(group) => group.locate_mut(id),
            Node::Object(_) => None,
        })
    }
}

/// 木の節。葉がオブジェクト、枝がグループ。
#[derive(Debug, Clone)]
pub enum Node {
    Object(Object),
    Group(Group),
}

impl From<Object> for Node {
    fn from(object: Object) -> Self {
        Node::Object(object)
    }
}

impl From<Group> for Node {
    fn from(group: Group) -> Self {
        Node::Group(group)
    }
}

impl Node {
    pub fn id(&self) -> ObjectId {
        match self {
            Node::Object(object) => object.id,
            Node::Group(group) => group.id,
        }
    }

    /// 親の座標系で変換する。
    ///
    /// グループは剛体の部分を自分の変換に取り込み、残り (拡大縮小・せん断・鏡映) は
    /// 子の座標へ焼き込む (§9)。剛体変換なら中の矩形や楕円は図形のまま残る。
    pub fn transform_by(&mut self, affine: Affine) {
        match self {
            Node::Object(object) => object.apply_affine(affine),
            Node::Group(group) => {
                let (rigid, rest) = Rigid::split(affine * group.transform.affine());
                group.transform = rigid;
                if rest != Affine::IDENTITY {
                    for child in &mut group.children {
                        child.transform_by(rest);
                    }
                }
            }
        }
    }

    /// 中のオブジェクト (葉ならそれ自身) をすべて書き換える。スタイルの変更に使う。
    pub fn for_each_object(&mut self, f: &mut impl FnMut(&mut Object)) {
        match self {
            Node::Object(object) => f(object),
            Node::Group(group) => {
                for child in &mut group.children {
                    child.for_each_object(f);
                }
            }
        }
    }

    /// 平行移動する。グループは自分の変換だけを動かし、子には触れない。
    pub fn translate(&mut self, delta: Vec2) {
        match self {
            Node::Object(object) => object.translate(delta),
            Node::Group(group) => group.transform.offset += delta,
        }
    }

    /// 代表点 (§4.1)。`world` はこの節の親の座標系からキャンバス座標への変換で、
    /// 返すのはキャンバス座標。グループは前順で最初の葉の代表点。葉が無ければ `None`。
    pub fn anchor(&self, world: Affine) -> Option<Point> {
        match self {
            Node::Object(object) => Some(world * object.anchor()),
            Node::Group(group) => {
                let world = compose(world, group.transform);
                group.children.iter().find_map(|child| child.anchor(world))
            }
        }
    }
}
