//! ドキュメントモデル (仕様書 §3.1)。
//!
//! ルート → レイヤー → (グループ →) オブジェクト の木。SVG のシーングラフに対応させてあり、
//! レイヤーとグループは `<g>`、オブジェクトは `<path>` などに落ちる。レイヤーは最上位の
//! グループで、型は同じ [`Group`] (§9)。
//!
//! グループは剛体変換 (平行移動と回転) だけを持つ ([`Rigid`])。オブジェクトの形は自分の
//! 座標系 (親のグループの内側) で持ち、キャンバス座標へは祖先の変換を重ねて運ぶ。
//! 外から木を読むときは [`Leaf`] を通す。`Leaf` の幾何はキャンバス座標で、`Object` の幾何は
//! 自分の座標系。取り違えないよう、型で分けてある (§9 の性能)。
//!
//! z順 (深さ優先の前順で葉だけを数えた通し番号) はどこにも持たず、外へも出さない。
//! エディタは [`ObjectId`] だけで扱い、順序が要るときは [`Document::leaves`] や
//! [`Document::next_leaf`] で辿る。
//!
//! §3.1 が要求する「すべての編集を Command として表現し undoツリーに積む」層は
//! [`crate::history`] にある。ここはドキュメントの形と当たり判定だけを持ち、
//! 編集はコマンド経由で入ってくる。
//!
//! | ファイル | 中身 |
//! |---|---|
//! | `style.rs` | 線と塗り |
//! | `shape.rs` | 図形の種類と変換 |
//! | `object.rs` | 葉と、その代表点・注目点・距離 |
//! | `tree.rs` | グループと節、剛体変換 |
//! | `leaf.rs` | 葉をキャンバス座標で読む・z順に辿る |
//! | `grouping.rs` | 消す・束ねる・ほどくときの居場所 |

use std::collections::HashSet;
use std::path::PathBuf;

use kurbo::{Affine, Rect, Size};

mod grouping;
mod leaf;
mod object;
mod shape;
mod style;
mod tree;

pub use leaf::{Leaf, Leaves};
pub use object::{Object, ObjectId};
#[cfg(test)]
pub use shape::RotatedRect;
pub use shape::{Image, Shape, Text, fit_centered};
pub use style::{Style, StylePatch, hex};
pub use tree::{Group, Node, Rigid};

use leaf::{LayerSkip, World};

/// キャンバスサイズの既定値。仕様に定めがないので暫定 (§9)。`:resize WxH` で変更する (M4)。
pub const DEFAULT_CANVAS: Size = Size::new(800.0, 600.0);

/// 節の居場所。undo で元の位置へ戻せるように、親と親の中の並び順を覚える (§9)。
#[derive(Debug, Clone)]
pub struct Placement {
    /// 親のグループ。レイヤーなら [`ROOT`]。
    pub parent: ObjectId,
    pub index: usize,
    pub node: Node,
}

/// 同じ親の中での並び替えで、1つの節がどこからどこへ移ったか (§4.1 の `>` `<`)。
///
/// 動いたものそれぞれについて、移動前と移動後の位置を持つ。動かなかったものの相対順は
/// 変わらないので、動いたものを抜いてから行き先の昇順に差し込めば移動後の並びに、
/// 移動前の位置へ差し込めば元の並びに戻る ([`crate::history::CommandKind::Reorder`])。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reposition {
    pub id: ObjectId,
    /// 並び替えの起きた親 (グループかレイヤー)。親をまたいでは動かさない。
    pub parent: ObjectId,
    pub from: usize,
    pub to: usize,
}

/// レイヤーの名前・表示・ロック (§4.4 の `:layername` `:layerhide` `:layerlock`)。
///
/// 履歴の `Layer` が前後の値を持つ。中身 (子) は含まないので、レイヤーが大きくても軽い。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerState {
    pub name: Option<String>,
    pub hidden: bool,
    pub locked: bool,
}

/// 木の根の ID。根の子がレイヤー。根そのものはオブジェクトでもレイヤーでもない。
pub const ROOT: ObjectId = ObjectId(u64::MAX);

#[derive(Debug, Clone)]
pub struct Document {
    /// キャンバスの論理サイズ。SVG の width/height と viewBox になる。
    /// 変更は `:resize` (履歴に積む) から行う。
    pub canvas: Size,
    /// 木の根。子はすべてレイヤー (グループ) で、少なくとも1枚ある。
    root: Group,
    /// 追記先のレイヤー (今のレイヤー)。`o` で作ったレイヤーか、`:layer` で選んだレイヤー。
    active_layer: ObjectId,
    /// 次に振る ID。オブジェクトもグループも同じ通し番号から取る。
    next_id: u64,
    /// トレース用の下敷き (§4.4 の `:background`、M12)。キャンバス座標の画像。
    ///
    /// 木の外に置くので、モーションもヒントもオペレータも届かない。描画ではすべての
    /// オブジェクトとグリッドより下に薄く敷く。変更は `:background` `:nobackground`
    /// (履歴に積む) から行う。
    pub background: Option<Image>,
    /// `:w` の保存先。一度も保存していなければ `None`。
    ///
    /// 未保存かどうかはドキュメントではなく履歴が知っている (保存した時点のノードと
    /// 現在位置の比較 / [`crate::history::History::is_modified`])。
    pub file: Option<PathBuf>,
}

impl Default for Document {
    fn default() -> Self {
        let mut document = Self {
            canvas: DEFAULT_CANVAS,
            root: Group {
                id: ROOT,
                name: None,
                transform: Rigid::IDENTITY,
                children: Vec::new(),
                hidden: false,
                locked: false,
            },
            active_layer: ROOT,
            next_id: 0,
            background: None,
            file: None,
        };
        let layer = document.new_layer("layer0");
        document.replace_layers(vec![layer]);
        document
    }
}

impl Document {
    /// レイヤーを下から順に。
    pub fn layers(&self) -> impl Iterator<Item = &Group> {
        self.root.children.iter().filter_map(|node| match node {
            Node::Group(group) => Some(group),
            Node::Object(_) => None,
        })
    }

    /// レイヤーをまるごと差し替える。SVG の読み込みで使う。追記先は最も上のレイヤーになる。
    pub fn replace_layers(&mut self, layers: Vec<Group>) {
        let mut layers = layers;
        if layers.is_empty() {
            layers.push(self.new_layer("layer0"));
        }
        // 読み込んだ文書では最も上のレイヤーに描く。下のレイヤーに描くと上のものに隠れるため。
        self.active_layer = layers[layers.len() - 1].id;
        self.root.children = layers.into_iter().map(Node::Group).collect();
    }

    pub fn set_canvas(&mut self, size: Size) {
        self.canvas = size;
    }

    /// 下敷きを差し替える。履歴 (`CommandKind::Background`) からだけ呼ぶ。
    pub fn set_background(&mut self, background: Option<Image>) {
        self.background = background;
    }

    fn fresh_id(&mut self) -> ObjectId {
        let id = ObjectId(self.next_id);
        self.next_id += 1;
        id
    }

    /// 新しい ID を振ったオブジェクトを組み立てる。ドキュメントにはまだ入れない。
    ///
    /// 挿入は編集コマンド経由で行うので (§3.1)、ここでは ID の発行だけを引き受ける。
    pub fn new_object(&mut self, shape: Shape, style: Style) -> Object {
        Object {
            id: self.fresh_id(),
            shape,
            style,
        }
    }

    /// 新しい ID を振った空のグループ。ドキュメントにはまだ入れない。
    pub fn new_group(&mut self, transform: Rigid) -> Group {
        Group {
            id: self.fresh_id(),
            name: None,
            transform,
            children: Vec::new(),
            hidden: false,
            locked: false,
        }
    }

    /// 新しい ID を振った空のレイヤー。ドキュメントにはまだ入れない。
    pub fn new_layer(&mut self, name: impl Into<String>) -> Group {
        Group {
            name: Some(name.into()),
            ..self.new_group(Rigid::IDENTITY)
        }
    }

    /// 節とその子孫すべてに新しい ID を振り直す。貼り付けで複製を作るときに使う (§9)。
    pub fn renumber(&mut self, node: &mut Node) {
        match node {
            Node::Object(object) => object.id = self.fresh_id(),
            Node::Group(group) => {
                group.id = self.fresh_id();
                for child in &mut group.children {
                    self.renumber(child);
                }
            }
        }
    }

    /// 葉 (オブジェクト) の数。モーションが数える数でもある。
    pub fn leaf_count(&self) -> usize {
        self.leaves().count()
    }

    /// 葉を z順 (深さ優先の前順) に。キャンバス座標への変換が付いてくる。
    ///
    /// 隠したレイヤーとロックしたレイヤーの葉は含めない (§4.4)。モーション・ヒント・選択・
    /// オペレータの対象はすべてここから引くので、それらからは見えなくなる。
    pub fn leaves(&self) -> Leaves<'_> {
        self.leaves_skipping(LayerSkip::HiddenOrLocked)
    }

    /// 描く葉を z順に。隠したレイヤーの葉だけを含めない (ロックしたレイヤーは描く)。
    pub fn drawn_leaves(&self) -> Leaves<'_> {
        self.leaves_skipping(LayerSkip::Hidden)
    }

    fn leaves_skipping(&self, skip: LayerSkip) -> Leaves<'_> {
        Leaves {
            nodes: self.root.children.iter(),
            world: World::IDENTITY,
            outer: Vec::new(),
            skip,
            layer: None,
            from_root: true,
        }
    }

    /// ID の指す葉。グループや、無い ID なら `None`。
    pub fn leaf(&self, id: ObjectId) -> Option<Leaf<'_>> {
        let (parent, index, world) = self.root.locate(id, Affine::IDENTITY)?;
        match &parent.children[index] {
            Node::Object(object) => Some(Leaf {
                object,
                layer: self.layer_of(id),
                world: World::from_affine(world),
            }),
            Node::Group(_) => None,
        }
    }

    /// `after` の次の葉 (§4.1 の `w`)。`None` なら最初の葉。`after` が最後なら `None`。
    pub fn next_leaf(&self, after: Option<ObjectId>) -> Option<Leaf<'_>> {
        let mut leaves = self.leaves();
        if let Some(id) = after {
            leaves.find(|leaf| leaf.id() == id)?;
        }
        leaves.next()
    }

    /// `before` の前の葉 (§4.1 の `b`)。`None` なら最後の葉。`before` が最初なら `None`。
    pub fn prev_leaf(&self, before: Option<ObjectId>) -> Option<Leaf<'_>> {
        let mut previous = None;
        for leaf in self.leaves() {
            if Some(leaf.id()) == before {
                return previous;
            }
            previous = Some(leaf);
        }
        match before {
            None => previous,
            Some(_) => None,
        }
    }

    /// ID の指すオブジェクト。形は自分の座標系のまま。
    #[cfg(test)]
    pub fn object_by_id(&self, id: ObjectId) -> Option<&Object> {
        let (parent, index, _) = self.root.locate(id, Affine::IDENTITY)?;
        match &parent.children[index] {
            Node::Object(object) => Some(object),
            Node::Group(_) => None,
        }
    }

    /// ID の指す節がドキュメントにあるか。
    pub fn contains(&self, id: ObjectId) -> bool {
        self.root.locate(id, Affine::IDENTITY).is_some()
    }

    /// ID を z順 (深さ優先の前順) に並べ直す。重複とドキュメントに無いものは落とす。
    pub fn in_z_order(&self, ids: &[ObjectId]) -> Vec<ObjectId> {
        fn walk(group: &Group, wanted: &HashSet<ObjectId>, out: &mut Vec<ObjectId>) {
            for child in &group.children {
                if wanted.contains(&child.id()) {
                    out.push(child.id());
                }
                if let Node::Group(group) = child {
                    walk(group, wanted, out);
                }
            }
        }
        let wanted: HashSet<ObjectId> = ids.iter().copied().collect();
        let mut out = Vec::with_capacity(wanted.len());
        walk(&self.root, &wanted, &mut out);
        out
    }

    /// 節の居場所 (親の ID と親の中の並び順)。
    pub fn location(&self, id: ObjectId) -> Option<(ObjectId, usize)> {
        let (parent, index, _) = self.root.locate(id, Affine::IDENTITY)?;
        Some((parent.id, index))
    }

    /// 親の子の数。並び替えの端を決めるのに使う。
    pub fn child_count(&self, parent: ObjectId) -> usize {
        self.group(parent).map_or(0, |group| group.children.len())
    }

    fn group(&self, id: ObjectId) -> Option<&Group> {
        if id == ROOT {
            return Some(&self.root);
        }
        let (parent, index, _) = self.root.locate(id, Affine::IDENTITY)?;
        match &parent.children[index] {
            Node::Group(group) => Some(group),
            Node::Object(_) => None,
        }
    }

    fn group_mut(&mut self, id: ObjectId) -> Option<&mut Group> {
        if id == ROOT {
            return Some(&mut self.root);
        }
        let (parent, index) = self.root.locate_mut(id)?;
        match &mut parent.children[index] {
            Node::Group(group) => Some(group),
            Node::Object(_) => None,
        }
    }

    /// 節を、祖先の変換を焼き込んでキャンバス座標で持ち直したもの。ヤンクに使う。
    ///
    /// 祖先の変換は剛体なので、矩形や楕円は図形のまま、グループは変換を持ち替えるだけで済む。
    pub fn canvas_node(&self, id: ObjectId) -> Option<Node> {
        let (parent, index, world) = self.root.locate(id, Affine::IDENTITY)?;
        let mut node = parent.children[index].clone();
        if world != Affine::IDENTITY {
            node.transform_by(world);
        }
        Some(node)
    }

    /// 追記先のレイヤー。
    pub fn active_layer(&self) -> ObjectId {
        match self.group(self.active_layer) {
            Some(_) => self.active_layer,
            None => self.layers().next().map_or(ROOT, |layer| layer.id),
        }
    }

    /// キャンバス座標の節を、追記先のレイヤーの末尾へ並べて置くときの居場所。
    ///
    /// 作図の確定やペーストのように、一度にいくつも足すときに使う。並べた順に添字を振り、
    /// レイヤーが変換を持っていればその内側の座標へ移す。ドキュメントは変えない。
    pub fn append_placements(&self, nodes: Vec<Node>) -> Vec<Placement> {
        self.append_placements_to(self.active_layer(), nodes)
    }

    /// [`Document::append_placements`] と同じだが、行き先のレイヤーを選ぶ (`:tolayer`)。
    pub fn append_placements_to(&self, parent: ObjectId, nodes: Vec<Node>) -> Vec<Placement> {
        let Some(layer) = self.group(parent) else {
            return Vec::new();
        };
        let start = layer.children.len();
        let inverse = (!layer.transform.is_identity()).then(|| layer.transform.affine().inverse());
        nodes
            .into_iter()
            .enumerate()
            .map(|(offset, mut node)| {
                if let Some(inverse) = inverse {
                    node.transform_by(inverse);
                }
                Placement {
                    parent,
                    index: start + offset,
                    node,
                }
            })
            .collect()
    }

    /// 指定した居場所に差し込む。undo による復元で使う。
    pub fn insert_placement(&mut self, placement: &Placement) {
        let Some(parent) = self.group_mut(placement.parent) else {
            return;
        };
        let index = placement.index.min(parent.children.len());
        parent.children.insert(index, placement.node.clone());
        // レイヤーを足したら (`o` とその redo)、そこが今のレイヤーになる。
        if placement.parent == ROOT {
            self.active_layer = placement.node.id();
        }
    }

    /// ID の指す節を取り出す。
    pub fn take_by_id(&mut self, id: ObjectId) -> Option<Placement> {
        let (parent, index) = self.root.locate_mut(id)?;
        let node = parent.children.remove(index);
        let parent = parent.id;
        // 今のレイヤーが消えたら (`o` の undo)、その下のレイヤーへ戻る。
        if parent == ROOT && id == self.active_layer {
            let below = index
                .saturating_sub(1)
                .min(self.root.children.len().saturating_sub(1));
            if let Some(layer) = self.root.children.get(below) {
                self.active_layer = layer.id();
            }
        }
        Some(Placement {
            parent,
            index,
            node,
        })
    }

    /// 今のレイヤーを変える (`:layer`)。レイヤーでなければ何もせず `false`。
    pub fn set_active_layer(&mut self, id: ObjectId) -> bool {
        let found = self.is_layer(id);
        if found {
            self.active_layer = id;
        }
        found
    }

    /// レイヤーの名前・表示・ロック。レイヤーでなければ `None`。
    pub fn layer_state(&self, id: ObjectId) -> Option<LayerState> {
        let layer = self.layers().find(|layer| layer.id == id)?;
        Some(LayerState {
            name: layer.name.clone(),
            hidden: layer.hidden,
            locked: layer.locked,
        })
    }

    /// レイヤーの名前・表示・ロックを書き換える。履歴 (`CommandKind::Layer`) からだけ呼ぶ。
    pub fn set_layer_state(&mut self, id: ObjectId, state: &LayerState) {
        if !self.is_layer(id) {
            return;
        }
        if let Some(layer) = self.group_mut(id) {
            layer.name.clone_from(&state.name);
            layer.hidden = state.hidden;
            layer.locked = state.locked;
        }
    }

    /// 節が入っているレイヤー (レイヤーそのものならそれ自身)。
    pub fn layer_of(&self, id: ObjectId) -> Option<ObjectId> {
        if self.is_layer(id) {
            return Some(id);
        }
        self.chain(id)?.first().copied()
    }

    /// 今のレイヤーのすぐ上に新しいレイヤーを置くときの居場所 (`o`)。名前は `layerN` のうち
    /// 使われていない最小の N。ドキュメントは変えない。
    pub fn new_layer_placement(&mut self) -> Placement {
        let active = self.active_layer();
        let index = self
            .layers()
            .position(|layer| layer.id == active)
            .map_or(0, |at| at + 1);
        let names: HashSet<String> = self.layers().filter_map(|l| l.name.clone()).collect();
        let name = (0..)
            .map(|n| format!("layer{n}"))
            .find(|name| !names.contains(name))
            .unwrap_or_default();
        Placement {
            parent: ROOT,
            index,
            node: Node::Group(self.new_layer(name)),
        }
    }

    /// 同じ ID のオブジェクトを丸ごと差し替える。並び順は変えない。
    ///
    /// 形は自分の座標系で渡す。テストで中身を書き換えるのに使う。
    #[cfg(test)]
    pub fn replace_object(&mut self, source: &Object) {
        if let Some((parent, index)) = self.root.locate_mut(source.id)
            && let Node::Object(object) = &mut parent.children[index]
        {
            *object = source.clone();
        }
    }

    /// 同じ ID の節 (オブジェクトかグループ) を丸ごと差し替える。並び順は変えない。
    ///
    /// 変形とスタイルの変更はこれで行う (履歴の `Replace`)。グループは子ごと差し替わる。
    pub fn replace_node(&mut self, source: &Node) {
        if let Some((parent, index)) = self.root.locate_mut(source.id()) {
            parent.children[index] = source.clone();
        }
    }

    /// ID の指す節。形は自分の座標系のまま。
    pub fn node(&self, id: ObjectId) -> Option<&Node> {
        let (parent, index, _) = self.root.locate(id, Affine::IDENTITY)?;
        Some(&parent.children[index])
    }

    /// 節の親の座標系からキャンバス座標への変換。
    pub fn parent_world(&self, id: ObjectId) -> Option<Affine> {
        self.root
            .locate(id, Affine::IDENTITY)
            .map(|(_, _, world)| world)
    }

    /// 節を囲むグループを、内側 (親) から外側へ。レイヤーと根は含めない。
    pub fn enclosing_groups(&self, id: ObjectId) -> Vec<ObjectId> {
        let mut chain = self.chain(id).unwrap_or_default();
        // 根から並んでいるので、先頭のレイヤーを落として裏返す。
        if !chain.is_empty() {
            chain.remove(0);
        }
        chain.reverse();
        chain
    }

    /// 根の子 (レイヤー) から親までの祖先の ID。根は含めない。無い ID なら `None`。
    fn chain(&self, id: ObjectId) -> Option<Vec<ObjectId>> {
        fn walk(group: &Group, id: ObjectId, path: &mut Vec<ObjectId>) -> bool {
            for child in &group.children {
                if child.id() == id {
                    return true;
                }
                if let Node::Group(inner) = child {
                    path.push(inner.id);
                    if walk(inner, id, path) {
                        return true;
                    }
                    path.pop();
                }
            }
            false
        }
        let mut path = Vec::new();
        walk(&self.root, id, &mut path).then_some(path)
    }

    /// 根の直下にあるか (レイヤーか)。
    pub fn is_layer(&self, id: ObjectId) -> bool {
        self.layers().any(|layer| layer.id == id)
    }

    /// `ids` のうち、祖先が同じ集合に入っていないものだけを z順に。グループとその中身を
    /// 一緒に選んでいたら、グループだけを残す (中身はグループに付いてくる)。
    pub fn outermost(&self, ids: &[ObjectId]) -> Vec<ObjectId> {
        let wanted: HashSet<ObjectId> = ids.iter().copied().collect();
        self.in_z_order(ids)
            .into_iter()
            .filter(|&id| {
                self.chain(id)
                    .is_some_and(|chain| !chain.iter().any(|a| wanted.contains(a)))
            })
            .collect()
    }

    /// 節の下にある葉を z順に (葉ならそれ自身)。キャンバス座標への変換が付いてくる。
    pub fn leaves_in(&self, id: ObjectId) -> Leaves<'_> {
        match self.root.locate(id, Affine::IDENTITY) {
            Some((parent, index, world)) => Leaves {
                nodes: parent.children[index..=index].iter(),
                world: World::from_affine(world),
                outer: Vec::new(),
                skip: LayerSkip::Nothing,
                layer: self.layer_of(id),
                from_root: false,
            },
            None => Leaves {
                nodes: [].iter(),
                world: World::IDENTITY,
                outer: Vec::new(),
                skip: LayerSkip::Nothing,
                layer: None,
                from_root: false,
            },
        }
    }

    /// 節のキャンバス座標の外接矩形。グループは中の葉すべてを囲む。葉が無ければ `None`。
    pub fn bounding_box(&self, id: ObjectId) -> Option<Rect> {
        self.leaves_in(id)
            .map(|leaf| leaf.bounding_box())
            .reduce(|a, b| a.union(b))
    }

    /// z順で n 番目の葉。テストで並びを読むのに使う。
    #[cfg(test)]
    pub fn nth_leaf(&self, n: usize) -> Option<&Object> {
        self.leaves().nth(n).map(|leaf| leaf.object)
    }

    /// 葉を z順に。形は自分の座標系のまま。テストで並びを読むのに使う。
    #[cfg(test)]
    pub fn objects(&self) -> impl Iterator<Item = &Object> {
        self.leaves().map(|leaf| leaf.object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{BezPath, Point, Vec2};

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
        for placement in document.append_placements(vec![object.into()]) {
            document.insert_placement(&placement);
        }
        id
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
        assert_eq!(doc.nth_leaf(1).unwrap().id, ids[1]);
        assert_eq!(doc.nth_leaf(1).unwrap().bounding_box().y0, 50.0);
    }

    #[test]
    fn z順で引ける() {
        let mut doc = Document::default();
        let first = push(&mut doc, 0.0, 0.0);
        let second = push(&mut doc, 100.0, 0.0);
        assert_eq!(doc.nth_leaf(0).unwrap().id, first);
        assert_eq!(doc.nth_leaf(1).unwrap().id, second);
        assert!(doc.nth_leaf(2).is_none());
        assert_eq!(doc.next_leaf(None).unwrap().id(), first);
        assert_eq!(doc.next_leaf(Some(first)).unwrap().id(), second);
        assert!(doc.next_leaf(Some(second)).is_none());
        assert_eq!(doc.prev_leaf(None).unwrap().id(), second);
        assert_eq!(doc.prev_leaf(Some(second)).unwrap().id(), first);
        assert!(doc.prev_leaf(Some(first)).is_none());
    }

    #[test]
    fn 取り出しと差し戻しで並び順が保たれる() {
        let mut doc = Document::default();
        let ids: Vec<_> = [0.0, 100.0, 200.0]
            .iter()
            .map(|&x| push(&mut doc, x, 0.0))
            .collect();

        let placement = doc.take_by_id(ids[1]).unwrap();
        assert_eq!(doc.leaf_count(), 2);
        assert_eq!(doc.nth_leaf(1).unwrap().id, ids[2]);

        doc.insert_placement(&placement);
        assert_eq!(doc.nth_leaf(1).unwrap().id, ids[1]);
        assert_eq!(doc.nth_leaf(2).unwrap().id, ids[2]);
    }
}

#[cfg(test)]
mod tree_tests {
    //! 木 (M11): グループの変換、前順の z順、居場所。
    use super::*;
    use kurbo::{BezPath, Line, Point, Vec2};
    use std::f64::consts::FRAC_PI_2;

    fn line(from: Point, to: Point) -> Shape {
        let mut path = BezPath::new();
        path.move_to(from);
        path.line_to(to);
        Shape::Path(path)
    }

    /// layer0 = [a, g1 = [b, g2 = [c]], d]。g1 は (100, 0) へ平行移動して 90° 回してある。
    fn nested() -> (Document, [ObjectId; 6]) {
        let mut doc = Document::default();
        let mut layer = doc.new_layer("layer0");
        let a = doc.new_object(line(Point::ZERO, Point::new(8.0, 0.0)), Style::default());
        let b = doc.new_object(line(Point::ZERO, Point::new(16.0, 0.0)), Style::default());
        let c = doc.new_object(
            Shape::rect(Rect::new(8.0, 8.0, 24.0, 16.0)),
            Style::default(),
        );
        let d = doc.new_object(line(Point::ZERO, Point::new(0.0, 8.0)), Style::default());
        let mut g2 = doc.new_group(Rigid::IDENTITY);
        let mut g1 = doc.new_group(Rigid {
            angle: FRAC_PI_2,
            offset: Vec2::new(100.0, 0.0),
        });
        let ids = [a.id, b.id, c.id, d.id, g1.id, g2.id];
        g2.push(c);
        g1.push(b);
        g1.push(g2);
        layer.push(a);
        layer.push(g1);
        layer.push(d);
        doc.replace_layers(vec![layer]);
        (doc, ids)
    }

    fn close(p: Point, q: Point) -> bool {
        (p - q).hypot() < 1e-9
    }

    #[test]
    fn 葉は前順に並びグループは数えない() {
        let (doc, [a, b, c, d, ..]) = nested();
        let order: Vec<ObjectId> = doc.leaves().map(|leaf| leaf.id()).collect();
        assert_eq!(order, vec![a, b, c, d]);
        assert_eq!(doc.leaf_count(), 4);
    }

    #[test]
    fn 代表点と注目点はキャンバス座標で返る() {
        let (doc, [_, b, c, ..]) = nested();
        // b の始点 (0,0) は g1 の変換で (100, 0) へ、終点 (16, 0) は (100, 16) へ。
        let leaf = doc.leaf(b).unwrap();
        assert!(close(leaf.anchor(), Point::new(100.0, 0.0)));
        assert!(close(leaf.snap_points()[1], Point::new(100.0, 16.0)));
        // 矩形の左上 (8, 8) は (92, 8) へ。外接矩形もキャンバス座標。
        let leaf = doc.leaf(c).unwrap();
        assert!(close(leaf.anchor(), Point::new(92.0, 8.0)));
        let b = leaf.bounding_box();
        assert!(
            (b.x0 - 84.0).abs() < 1e-9 && (b.y0 - 8.0).abs() < 1e-9,
            "{b:?}"
        );
        assert!(
            (b.x1 - 92.0).abs() < 1e-9 && (b.y1 - 24.0).abs() < 1e-9,
            "{b:?}"
        );
    }

    #[test]
    fn 当たり判定はカーソルを内側の座標へ移して測る() {
        let (doc, [_, b, ..]) = nested();
        let leaf = doc.leaf(b).unwrap();
        // キャンバスでは b は (100, 0)-(100, 16) の縦線。
        assert!(
            leaf.object
                .distance_to(leaf.to_local(Point::new(100.0, 8.0)))
                < 1e-6
        );
        assert!(
            (leaf
                .object
                .distance_to(leaf.to_local(Point::new(108.0, 8.0)))
                - 8.0)
                .abs()
                < 1e-6
        );
        let crossing = Line::new(
            leaf.to_local(Point::new(90.0, 8.0)),
            leaf.to_local(Point::new(110.0, 8.0)),
        );
        assert!(leaf.object.distance_to_line(crossing) < 1e-6);
        // 回す前の位置 (横線) には当たらない。
        assert!(leaf.object.distance_to(leaf.to_local(Point::new(8.0, 0.0))) > 50.0);
    }

    #[test]
    fn 次と前の葉はグループをまたいで辿る() {
        let (doc, [a, b, c, d, ..]) = nested();
        assert_eq!(doc.next_leaf(Some(a)).unwrap().id(), b);
        assert_eq!(doc.next_leaf(Some(c)).unwrap().id(), d);
        assert_eq!(doc.prev_leaf(Some(d)).unwrap().id(), c);
        assert_eq!(doc.prev_leaf(Some(b)).unwrap().id(), a);
    }

    #[test]
    fn z順はグループも前順で並べる() {
        let (doc, [a, b, c, d, g1, g2]) = nested();
        assert_eq!(doc.in_z_order(&[d, g2, a, c, g1, d]), vec![a, g1, g2, c, d]);
        assert_eq!(doc.in_z_order(&[b, ObjectId(9999)]), vec![b]);
    }

    #[test]
    fn 居場所は親のidと親の中の位置() {
        let (doc, [a, b, c, _, g1, g2]) = nested();
        let layer = doc.layers().next().unwrap().id;
        assert_eq!(doc.location(a), Some((layer, 0)));
        assert_eq!(doc.location(g1), Some((layer, 1)));
        assert_eq!(doc.location(b), Some((g1, 0)));
        assert_eq!(doc.location(c), Some((g2, 0)));
        assert_eq!(doc.location(layer), Some((ROOT, 0)));
        assert_eq!(doc.child_count(g1), 2);
    }

    #[test]
    fn 子がすべて消えるグループはグループごと消す() {
        let (doc, [_, b, c, _, g1, g2]) = nested();
        // c だけ消すと g2 が空になるので g2 ごと。
        let ids: Vec<ObjectId> = doc
            .placements_for_delete(&[c])
            .iter()
            .map(|p| p.node.id())
            .collect();
        assert_eq!(ids, vec![g2]);
        // b と c を消すと g1 が空になる。
        let placements = doc.placements_for_delete(&[b, c]);
        assert_eq!(placements.len(), 1);
        assert_eq!(placements[0].node.id(), g1);
        // レイヤーは空になっても残す。
        let all: Vec<ObjectId> = doc.leaves().map(|leaf| leaf.id()).collect();
        let placements = doc.placements_for_delete(&all);
        assert!(placements.iter().all(|p| p.parent != ROOT));
    }

    #[test]
    fn キャンバス座標で持ち直すと変換が焼き込まれる() {
        let (doc, [_, _, c, _, _, g2]) = nested();
        // 剛体変換なので矩形は矩形のまま。
        let Some(Node::Object(object)) = doc.canvas_node(c) else {
            panic!("葉のはず");
        };
        let Shape::Rect(rect) = object.shape else {
            panic!("矩形のまま");
        };
        assert!(close(object.anchor(), Point::new(92.0, 8.0)), "{rect:?}");
        // グループは変換を持ち替えるだけで、子は触らない。
        let Some(Node::Group(group)) = doc.canvas_node(g2) else {
            panic!("グループのはず");
        };
        assert!((group.transform.angle - FRAC_PI_2).abs() < 1e-12);
        assert!(matches!(&group.children[0], Node::Object(o) if o.id == c));
    }

    #[test]
    fn 剛体と残りに分ける() {
        let affine = Affine::translate((10.0, 20.0)) * Affine::rotate(0.5) * Affine::scale(2.0);
        let (rigid, rest) = Rigid::split(affine);
        assert!((rigid.angle - 0.5).abs() < 1e-12);
        assert!((rigid.offset - Vec2::new(10.0, 20.0)).hypot() < 1e-12);
        let back = rigid.affine() * rest;
        for (x, y) in back.as_coeffs().iter().zip(affine.as_coeffs()) {
            assert!((x - y).abs() < 1e-9);
        }
        // 剛体変換なら残りはちょうど恒等変換。
        let (_, rest) = Rigid::split(Affine::translate((3.0, 4.0)) * Affine::rotate(1.1));
        assert_eq!(rest, Affine::IDENTITY);
    }

    #[test]
    fn グループを拡大すると子へ焼き込み剛体の部分だけ持つ() {
        let (doc, [.., g1, _]) = nested();
        let mut node = doc.canvas_node(g1).unwrap();
        node.transform_by(Affine::scale(2.0));
        let Node::Group(group) = &node else {
            panic!("グループのはず")
        };
        assert!((group.transform.angle - FRAC_PI_2).abs() < 1e-12);
        assert!((group.transform.offset - Vec2::new(200.0, 0.0)).hypot() < 1e-9);
        // b (長さ16) は長さ32になる。
        let Node::Object(b) = &group.children[0] else {
            panic!()
        };
        assert!((b.bounding_box().width() - 32.0).abs() < 1e-9);
        // 代表点はキャンバスで (200, 0)。
        assert!(close(
            node.anchor(Affine::IDENTITY).unwrap(),
            Point::new(200.0, 0.0)
        ));
    }
}
