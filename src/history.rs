//! 編集コマンドと undoツリー (仕様書 §3.1)。
//!
//! すべての編集はコマンドとして表現し、undo/redo はその逆適用と再適用で行う。
//! 履歴は線形ではなく木になっている。undo してから別の編集をすると枝が分かれ、
//! 古い枝も残る。`u` / `<C-r>` は最新の枝だけを行き来する。任意の節へ移るのは
//! [`History::goto`] (§4.5 の `vink.history_goto`) で、これも同じ逆適用と再適用を使う。

use std::time::SystemTime;

use kurbo::Size;

use crate::document::{self, Document, Placement, Reposition};

/// 編集の単位 (§3.1)。適用と逆適用ができる。
#[allow(dead_code, reason = "timestamp を読むのは履歴リプレイ (§8) から")]
#[derive(Debug, Clone)]
pub struct Command {
    pub kind: CommandKind,
    /// §3.1 が要求する記録。挙動には影響せず、履歴リプレイ (§8) で使う。
    pub timestamp: SystemTime,
}

impl Command {
    pub fn new(kind: CommandKind) -> Self {
        Self {
            kind,
            timestamp: SystemTime::now(),
        }
    }

    fn apply(&self, document: &mut Document) {
        match &self.kind {
            CommandKind::Insert(placements) => insert_all(document, placements),
            CommandKind::Delete(placements) => remove_all(document, placements),
            CommandKind::Replace { after, .. } => replace_all(document, after),
            CommandKind::Reorder(moves) => reorder_all(document, moves, |m| m.to),
            CommandKind::Resize { to, .. } => document.set_canvas(*to),
            CommandKind::Background { after, .. } => document.set_background(after.clone()),
            CommandKind::Layer { id, after, .. } => document.set_layer_state(*id, after),
            CommandKind::Group(commands) => {
                for command in commands {
                    command.apply(document);
                }
            }
        }
    }

    fn revert(&self, document: &mut Document) {
        match &self.kind {
            CommandKind::Insert(placements) => remove_all(document, placements),
            CommandKind::Delete(placements) => insert_all(document, placements),
            CommandKind::Replace { before, .. } => replace_all(document, before),
            CommandKind::Reorder(moves) => reorder_all(document, moves, |m| m.from),
            CommandKind::Resize { from, .. } => document.set_canvas(*from),
            CommandKind::Background { before, .. } => document.set_background(before.clone()),
            CommandKind::Layer { id, before, .. } => document.set_layer_state(*id, before),
            CommandKind::Group(commands) => {
                // 積んだ順の逆から戻す。
                for command in commands.iter().rev() {
                    command.revert(document);
                }
            }
        }
    }
}

/// コマンドの種類。対象と引数は各 variant が持つ。
#[derive(Debug, Clone)]
pub enum CommandKind {
    /// 節 (オブジェクトかグループ) の追加。逆適用すると削除になる。
    ///
    /// 居場所は「親の ID + 親の中の位置」で持つ ([`Placement`])。グループを足すときは
    /// 子ごと1つの節として持つ。
    Insert(Vec<Placement>),
    /// 節の削除。逆適用すると元の親の元の位置へ戻る。グループは子ごと戻る。
    Delete(Vec<Placement>),
    /// オブジェクトを丸ごと差し替える。変形 (§4.1 の `m` `s` `r`) とスタイルの変更
    /// (§4.4 の `:fill` `:stroke`) はこれで表す。
    ///
    /// 変える前と後のスナップショットを ObjectId で差し替えるだけなので、逆適用は
    /// 必ず元の姿に戻る。逆行列で戻す形だと、倍率 0 で特異になり、せん断でパスへ
    /// 降格した矩形も矩形へ戻らない (§9)。並び順は変えない。
    ///
    /// 差し替えるのは節 (オブジェクトかグループ) で、グループは子ごと差し替わる。グループの
    /// 移動や回転は変換だけが、拡大縮小は子の座標が変わる (§9)。
    Replace {
        before: Vec<document::Node>,
        after: Vec<document::Node>,
    },
    /// 同じ親の中での並び替え (§4.1 の `>` `<`)。z順が変わる。
    ///
    /// `Insert` / `Delete` と同じく居場所 (親と並び順) を持ち、逆適用で移動前の位置へ
    /// 差し戻すので、元の並びに必ず戻る。中身は変えない。
    Reorder(Vec<Reposition>),
    /// キャンバスサイズの変更 (§4.4 の `:resize`)。
    Resize { from: Size, to: Size },
    /// 下敷きの差し替え (§4.4 の `:background` `:nobackground`、M12)。`None` は下敷き無し。
    Background {
        before: Option<document::Image>,
        after: Option<document::Image>,
    },
    /// レイヤーの名前・表示・ロックの変更 (§4.4 の `:layername` `:layerhide` `:layerlock` など)。
    Layer {
        id: document::ObjectId,
        before: document::LayerState,
        after: document::LayerState,
    },
    /// 複数の編集をまとめて1つの undo 単位にしたもの (§3.1)。
    ///
    /// マクロ再生のように、一度の打鍵が内部で何度も編集を起こす場合に使う。
    /// 逆適用は逆順に行う。
    Group(Vec<Command>),
}

impl CommandKind {
    /// 種類の名前 (§4.5 の `vink.history()` の `label`)。
    pub fn label(&self) -> &'static str {
        match self {
            Self::Insert(_) => "insert",
            Self::Delete(_) => "delete",
            Self::Replace { .. } => "replace",
            Self::Reorder(_) => "reorder",
            Self::Resize { .. } => "resize",
            Self::Background { .. } => "background",
            Self::Layer { .. } => "layer",
            Self::Group(_) => "group",
        }
    }
}

/// [`History::goto`] が移れない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GotoError {
    /// その番号の節が無い。
    UnknownNode,
    /// グループの記録中で、まだノードになっていない編集が溜まっている。
    Recording,
}

fn replace_all(document: &mut Document, nodes: &[document::Node]) {
    for node in nodes {
        document.replace_node(node);
    }
}

/// 差し込みは親ごとに並び順の昇順に行う。降順だと後続の位置がずれる。
///
/// 1つのコマンドの居場所どうしは、互いの子孫にならない (消すときは丸ごと消える最も上の節だけを
/// 持つ / [`Document::placements_for_delete`])。親が違えば差し込む順は結果に効かない。
fn insert_all(document: &mut Document, placements: &[Placement]) {
    let mut sorted: Vec<&Placement> = placements.iter().collect();
    sorted.sort_by_key(|p| (p.parent, p.index));
    for placement in sorted {
        document.insert_placement(placement);
    }
}

/// 取り除くのは降順。昇順だと先に消したぶんだけ後続の位置がずれる。
fn remove_all(document: &mut Document, placements: &[Placement]) {
    let mut sorted: Vec<&Placement> = placements.iter().collect();
    sorted.sort_by_key(|p| (p.parent, p.index));
    for placement in sorted.into_iter().rev() {
        document.take_by_id(placement.node.id());
    }
}

/// 動いたものを抜き、`index` が返す位置の昇順に差し戻す。
///
/// 抜いた残りは相対順を保っているので、昇順に差し込めば各自がちょうどその位置に着く。
fn reorder_all(
    document: &mut Document,
    moves: &[Reposition],
    index: impl Fn(&Reposition) -> usize,
) {
    let mut taken: Vec<Placement> = moves
        .iter()
        .filter_map(|m| {
            let node = document.take_by_id(m.id)?.node;
            Some(Placement {
                parent: m.parent,
                index: index(m),
                node,
            })
        })
        .collect();
    taken.sort_by_key(|p| (p.parent, p.index));
    for placement in &taken {
        document.insert_placement(placement);
    }
}

#[derive(Debug, Clone)]
struct Node {
    command: Command,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// 記録中のグループ。マクロ再生のあいだ、編集をここへ溜める。
#[derive(Debug, Clone, Default)]
struct GroupRecording {
    commands: Vec<Command>,
    /// 入れ子の深さ。最も外側が閉じたときだけ履歴へ積む。
    depth: u32,
}

/// 履歴の今の位置の控え。`History::squash_since` で、ここから後に積んだ編集を1つにまとめる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryMark {
    /// 木の上の位置。`None` は何も適用していない状態。
    Node(Option<usize>),
    /// グループ記録中 (マクロ再生など) だったときの、溜まっていた編集の数。
    InGroup(usize),
}

/// 最後に保存したときの状態が、木のどこにあるか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SavePoint {
    /// このノードを適用し終えた状態で保存した。`None` は何も適用していない状態。
    At(Option<usize>),
    /// 保存した状態がどのノードとも一致しない。マクロ再生の途中で保存し、
    /// そのあと同じ再生の中でさらに編集した場合だけ起きる。
    Nowhere,
}

impl Default for SavePoint {
    /// 開いた (または白紙から始めた) 直後は、保存済みと同じ扱い。
    fn default() -> Self {
        Self::At(None)
    }
}

/// undoツリー (§3.1)。
///
/// 未保存かどうかもここで判定する。保存した時点のノードを覚えておき、現在位置と
/// 比べる。ドキュメントに「変わったか」の旗を持たせると、変形のプレビューや、
/// 結果的に何も変えなかった操作でも旗が立ってしまう (§9)。
#[derive(Debug, Clone, Default)]
pub struct History {
    nodes: Vec<Node>,
    /// ルート直下の枝。まだ何も編集していない状態からの分岐。
    roots: Vec<usize>,
    /// 現在位置。`None` は「何も適用していない」状態。
    current: Option<usize>,
    /// グループ記録中のみ存在する。
    group: Option<GroupRecording>,
    /// 最後に保存した状態。
    saved: SavePoint,
    /// グループ記録中に保存したとき、その時点でグループに溜まっていた編集の数。
    /// グループを閉じたときに保存位置を決めるのに使う。
    saved_in_group: Option<usize>,
}

impl History {
    /// 最後の保存から変わっているか。undo で保存した時点へ戻れば `false` に戻る。
    pub fn is_modified(&self) -> bool {
        if let Some(group) = &self.group {
            // 記録中のグループは、まだノードになっていない編集を抱えている。
            return match self.saved_in_group {
                Some(count) => count != group.commands.len(),
                None => !group.commands.is_empty() || self.saved != SavePoint::At(self.current),
            };
        }
        self.saved != SavePoint::At(self.current)
    }

    /// いまの状態を保存済みとして覚える。
    pub fn mark_saved(&mut self) {
        match &self.group {
            // グループはまだノードになっていないので、閉じるまで位置が決まらない。
            Some(group) => self.saved_in_group = Some(group.commands.len()),
            None => self.saved = SavePoint::At(self.current),
        }
    }

    /// グループの記録を始める。閉じるまでの編集は1つの undo 単位にまとまる (§3.1)。
    ///
    /// 入れ子で呼ばれても、最も外側が閉じたときにだけ履歴へ積む。
    pub fn begin_group(&mut self) {
        let group = self.group.get_or_insert_with(GroupRecording::default);
        group.depth += 1;
    }

    /// グループの記録を終える。溜めた編集を1つのコマンドとして積む。
    ///
    /// 編集が1つも起きなかった場合は、何もしない空のノードを作らない。
    pub fn end_group(&mut self) {
        let Some(group) = self.group.as_mut() else {
            return;
        };
        group.depth -= 1;
        if group.depth > 0 {
            return;
        }
        let commands = std::mem::take(&mut group.commands);
        self.group = None;
        let count = commands.len();
        match count {
            0 => {}
            // 1つだけなら包む意味がないので、そのまま積む。
            1 => self.push_node(commands.into_iter().next().expect("1つある")),
            _ => self.push_node(Command::new(CommandKind::Group(commands))),
        }
        // グループの途中で保存していたら、保存位置をここで決める。最後まで溜めたあと
        // だったならできたノードが保存した状態で、途中ならどのノードとも一致しない。
        if let Some(saved_count) = self.saved_in_group.take() {
            self.saved = if saved_count == count {
                SavePoint::At(self.current)
            } else if saved_count == 0 {
                // 何も溜まっていないうちの保存は、グループを始める前の状態。
                // いま積んだノードの親にあたる。
                SavePoint::At(self.current.and_then(|index| self.nodes[index].parent))
            } else {
                SavePoint::Nowhere
            };
        }
    }

    /// 今の位置を控える。
    pub fn mark(&self) -> HistoryMark {
        match &self.group {
            Some(group) => HistoryMark::InGroup(group.commands.len()),
            None => HistoryMark::Node(self.current),
        }
    }

    /// `mark` から後に積んだ編集を、1つの undo 単位にまとめ直す。
    ///
    /// ドローモードの `i` から `ESC` までを1回の `u` で戻すのに使う (§4.2。vim の挿入と同じ)。
    /// 作図の途中で区切りごとに積んだノードはそのまま古い枝として残し、それらのコマンドを
    /// 順に並べた1つのノードを `mark` の子として足す。適用済みなので、ドキュメントには触らない。
    /// redo は最後に作られた枝を辿るので、まとめたほうが選ばれる。
    pub fn squash_since(&mut self, mark: HistoryMark) {
        match (mark, self.group.as_mut()) {
            (HistoryMark::InGroup(start), Some(group)) => {
                if group.commands.len() <= start + 1 {
                    return;
                }
                let tail = group.commands.split_off(start);
                group.commands.push(Command::new(CommandKind::Group(tail)));
            }
            (HistoryMark::Node(start), None) => {
                // 現在位置から mark まで親を辿る。辿り着けなければ (途中で undo した等) 何もしない。
                let mut chain = Vec::new();
                let mut at = self.current;
                while at != start {
                    let Some(index) = at else {
                        return;
                    };
                    chain.push(index);
                    at = self.nodes[index].parent;
                }
                if chain.len() <= 1 {
                    return;
                }
                chain.reverse();
                let saved_inside =
                    matches!(self.saved, SavePoint::At(Some(i)) if chain.contains(&i));
                let commands = chain
                    .iter()
                    .map(|&index| self.nodes[index].command.clone())
                    .collect();
                self.current = start;
                self.push_node(Command::new(CommandKind::Group(commands)));
                if saved_inside {
                    // 作図の途中で保存していた状態は、まとめたあとのどのノードとも一致しない。
                    self.saved = SavePoint::Nowhere;
                }
            }
            // 記録の開け閉めをまたいだ控えは使えない。まとめずにおく。
            _ => {}
        }
    }

    /// コマンドを適用し、現在位置の子として積む。
    ///
    /// グループ記録中は履歴に積まず、グループへ溜める。
    pub fn push(&mut self, command: Command, document: &mut Document) {
        command.apply(document);
        if let Some(group) = self.group.as_mut() {
            group.commands.push(command);
            return;
        }
        self.push_node(command);
    }

    /// 適用済みのコマンドをノードとして積む。
    fn push_node(&mut self, command: Command) {
        let index = self.nodes.len();
        self.nodes.push(Node {
            command,
            parent: self.current,
            children: Vec::new(),
        });
        match self.current {
            Some(parent) => self.nodes[parent].children.push(index),
            None => self.roots.push(index),
        }
        self.current = Some(index);
    }

    /// 現在のコマンドを逆適用して1つ戻る。戻れたら true。
    ///
    /// グループ記録中は、そのグループの中だけで戻す。外側の履歴に触ると、
    /// グループを閉じたときに実際の状態と食い違うため。
    pub fn undo(&mut self, document: &mut Document) -> bool {
        if let Some(group) = self.group.as_mut() {
            let Some(command) = group.commands.pop() else {
                return false;
            };
            command.revert(document);
            return true;
        }
        let Some(index) = self.current else {
            return false;
        };
        self.nodes[index].command.revert(document);
        self.current = self.nodes[index].parent;
        true
    }

    /// 最新の枝へ1つ進んで再適用する。進めたら true。
    ///
    /// グループ記録中は、戻したコマンドを保持していないので何もしない。
    pub fn redo(&mut self, document: &mut Document) -> bool {
        if self.group.is_some() {
            return false;
        }
        let children = match self.current {
            Some(index) => &self.nodes[index].children,
            None => &self.roots,
        };
        // 分岐しているときは、最後に作られた枝を辿る (vim の undo tree と同じ)。
        let Some(&next) = children.last() else {
            return false;
        };
        self.nodes[next].command.apply(document);
        self.current = Some(next);
        true
    }

    /// いまの位置。`None` は何も適用していない根。
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// 木の節の数。
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// `index` 番目の節の (親、種類の名前)。範囲外なら `None`。
    pub fn node(&self, index: usize) -> Option<(Option<usize>, &'static str)> {
        self.nodes
            .get(index)
            .map(|node| (node.parent, node.command.kind.label()))
    }

    /// 履歴の位置を `target` へ移す (§4.5 の `vink.history_goto`)。
    ///
    /// 今の位置と目的の節の共通の先祖まで戻り、そこから目的の節へ適用し直す。
    /// `None` は根 (何も適用していない状態)。新しいノードは作らないので、枝をまたいでも
    /// 木は変わらず、未保存の判定 (`is_modified`) も今の位置との比較のまま正しい。
    /// 今の位置へ移るのは何もしない。
    ///
    /// グループ記録中は、まだノードになっていない溜めた編集が取り残されるので移れない
    /// (今の位置へでも。ドキュメントは溜めた編集の分だけ節の状態から進んでいる)。
    /// 何も溜まっていないときだけ、グループの行き先を変える。
    pub fn goto(
        &mut self,
        target: Option<usize>,
        document: &mut Document,
    ) -> Result<(), GotoError> {
        if target.is_some_and(|index| index >= self.nodes.len()) {
            return Err(GotoError::UnknownNode);
        }
        if self
            .group
            .as_ref()
            .is_some_and(|group| !group.commands.is_empty())
        {
            return Err(GotoError::Recording);
        }
        if target == self.current {
            return Ok(());
        }
        // 今の位置と目的の位置から、それぞれ親を根まで辿る。
        let chain = |from: Option<usize>| {
            let mut chain = Vec::new();
            let mut at = from;
            while let Some(index) = at {
                chain.push(index);
                at = self.nodes[index].parent;
            }
            chain
        };
        let from_here = chain(self.current);
        let to_there = chain(target);
        // 両方の鎖の末尾 (根側) から共通の先祖まで数える。
        let shared = from_here
            .iter()
            .rev()
            .zip(to_there.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        for &index in &from_here[..from_here.len() - shared] {
            self.nodes[index].command.revert(document);
        }
        for &index in to_there[..to_there.len() - shared].iter().rev() {
            self.nodes[index].command.apply(document);
        }
        self.current = target;
        // グループの始まりで保存していたなら、保存した状態は移動前の節だった。
        if self.group.is_some() && self.saved_in_group == Some(0) {
            self.saved_in_group = None;
            self.saved = SavePoint::At(from_here.first().copied());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{ObjectId, Reposition, Rigid, Shape, Style};
    use kurbo::{BezPath, Point};

    fn line_at(x: f64) -> Shape {
        let mut path = BezPath::new();
        path.move_to(Point::new(x, 0.0));
        path.line_to(Point::new(x + 8.0, 8.0));
        Shape::Path(path)
    }

    /// オブジェクトを1つ足すコマンドを積む。
    fn add(history: &mut History, document: &mut Document, x: f64) {
        let object = document.new_object(line_at(x), Style::default());
        let placements = document.append_placements(vec![object.into()]);
        history.push(Command::new(CommandKind::Insert(placements)), document);
    }

    /// z順で n 番目の葉の ID。
    fn id_at(document: &Document, n: usize) -> ObjectId {
        document.nth_leaf(n).unwrap().id
    }

    /// z順で n 番目のオブジェクトを消すコマンドを積む。
    fn remove(history: &mut History, document: &mut Document, n: usize) {
        let placements = document.placements_for_delete(&[id_at(document, n)]);
        history.push(Command::new(CommandKind::Delete(placements)), document);
    }

    fn xs(document: &Document) -> Vec<f64> {
        document
            .leaves()
            .map(|leaf| leaf.bounding_box().x0)
            .collect()
    }

    #[test]
    fn 挿入をundoすると消えてredoで戻る() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        add(&mut history, &mut document, 100.0);
        assert_eq!(xs(&document), vec![0.0, 100.0]);

        assert!(history.undo(&mut document));
        assert_eq!(xs(&document), vec![0.0]);
        assert!(history.undo(&mut document));
        assert_eq!(xs(&document), Vec::<f64>::new());

        assert!(history.redo(&mut document));
        assert!(history.redo(&mut document));
        assert_eq!(xs(&document), vec![0.0, 100.0]);
    }

    #[test]
    fn 並び替えをundoすると元の並びへ戻る() {
        let (mut history, mut document) = (History::default(), Document::default());
        for x in [0.0, 100.0, 200.0, 300.0, 400.0] {
            add(&mut history, &mut document, x);
        }
        let layer = document.active_layer();
        // 0番目を3つ前へ、4番目を2つ後ろへ。動かないものの相対順は保たれる。
        let moves = vec![
            Reposition {
                id: id_at(&document, 0),
                parent: layer,
                from: 0,
                to: 3,
            },
            Reposition {
                id: id_at(&document, 4),
                parent: layer,
                from: 4,
                to: 1,
            },
        ];
        history.push(Command::new(CommandKind::Reorder(moves)), &mut document);
        assert_eq!(xs(&document), vec![100.0, 400.0, 200.0, 0.0, 300.0]);

        assert!(history.undo(&mut document));
        assert_eq!(xs(&document), vec![0.0, 100.0, 200.0, 300.0, 400.0]);
        assert!(history.redo(&mut document));
        assert_eq!(xs(&document), vec![100.0, 400.0, 200.0, 0.0, 300.0]);
    }

    #[test]
    fn 削除をundoすると元の位置へ戻る() {
        let (mut history, mut document) = (History::default(), Document::default());
        for x in [0.0, 100.0, 200.0] {
            add(&mut history, &mut document, x);
        }
        // 真ん中を消す
        remove(&mut history, &mut document, 1);
        assert_eq!(xs(&document), vec![0.0, 200.0]);

        assert!(history.undo(&mut document));
        assert_eq!(xs(&document), vec![0.0, 100.0, 200.0], "並び順ごと戻る");
    }

    #[test]
    fn 複数削除の逆適用でも並び順が保たれる() {
        let (mut history, mut document) = (History::default(), Document::default());
        for x in [0.0, 100.0, 200.0, 300.0] {
            add(&mut history, &mut document, x);
        }
        let ids = [id_at(&document, 1), id_at(&document, 2)];
        let placements = document.placements_for_delete(&ids);
        history.push(Command::new(CommandKind::Delete(placements)), &mut document);
        assert_eq!(xs(&document), vec![0.0, 300.0]);

        history.undo(&mut document);
        assert_eq!(xs(&document), vec![0.0, 100.0, 200.0, 300.0]);
    }

    #[test]
    fn 何もない状態のundoとredoは失敗する() {
        let (mut history, mut document) = (History::default(), Document::default());
        assert!(!history.undo(&mut document));
        assert!(!history.redo(&mut document));
    }

    #[test]
    fn undo後に編集すると枝が分かれる() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        add(&mut history, &mut document, 100.0);
        history.undo(&mut document);
        assert_eq!(xs(&document), vec![0.0]);

        // ここで別の編集をすると、100.0 の枝とは別の枝ができる
        add(&mut history, &mut document, 200.0);
        assert_eq!(xs(&document), vec![0.0, 200.0]);

        // redo は最新の枝 (200.0 側) を辿るので、undo 前の 100.0 は戻ってこない
        history.undo(&mut document);
        assert!(history.redo(&mut document));
        assert_eq!(xs(&document), vec![0.0, 200.0]);
    }

    #[test]
    fn 差し替えはundoで前のスナップショットへ戻る() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        let before = document.nth_leaf(0).unwrap().clone();
        // 矩形を潰したような、逆変換では戻せない形に差し替える。
        let mut after = before.clone();
        after.shape = Shape::rect(kurbo::Rect::new(5.0, 5.0, 5.0, 5.0));
        history.push(
            Command::new(CommandKind::Replace {
                before: vec![before.clone().into()],
                after: vec![after.clone().into()],
            }),
            &mut document,
        );
        assert_eq!(document.nth_leaf(0).unwrap().shape, after.shape);

        history.undo(&mut document);
        assert_eq!(document.nth_leaf(0).unwrap().shape, before.shape);
        history.redo(&mut document);
        assert_eq!(document.nth_leaf(0).unwrap().shape, after.shape);
    }

    #[test]
    fn 保存した時点と比べて未保存かを決める() {
        let (mut history, mut document) = (History::default(), Document::default());
        assert!(!history.is_modified(), "白紙は保存済みと同じ");
        add(&mut history, &mut document, 0.0);
        assert!(history.is_modified());
        history.mark_saved();
        assert!(!history.is_modified());

        add(&mut history, &mut document, 100.0);
        assert!(history.is_modified());
        // undo で保存した時点へ戻れば未保存ではなくなる (vim と同じ)
        history.undo(&mut document);
        assert!(!history.is_modified());
        // 保存より前へ戻ると、また未保存
        history.undo(&mut document);
        assert!(history.is_modified());
    }

    #[test]
    fn 別の枝へ移ると保存した時点から外れる() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        history.mark_saved();
        history.undo(&mut document);
        add(&mut history, &mut document, 100.0);
        assert!(history.is_modified());
    }

    #[test]
    fn グループの途中で保存したときの扱い() {
        // グループの最後で保存したら、できたノードが保存した状態。
        let (mut history, mut document) = (History::default(), Document::default());
        history.begin_group();
        add(&mut history, &mut document, 0.0);
        add(&mut history, &mut document, 100.0);
        history.mark_saved();
        assert!(!history.is_modified());
        history.end_group();
        assert!(!history.is_modified());

        // 始めてすぐ保存したら、グループの前の状態が保存した状態。
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        history.begin_group();
        history.mark_saved();
        add(&mut history, &mut document, 100.0);
        assert!(history.is_modified());
        history.end_group();
        assert!(history.is_modified());
        history.undo(&mut document);
        assert!(!history.is_modified());

        // 途中で保存してさらに編集したら、どのノードとも一致しない。
        let (mut history, mut document) = (History::default(), Document::default());
        history.begin_group();
        add(&mut history, &mut document, 0.0);
        history.mark_saved();
        add(&mut history, &mut document, 100.0);
        history.end_group();
        assert!(history.is_modified());
        history.undo(&mut document);
        assert!(history.is_modified());
    }

    #[test]
    fn 古い枝も木に残っている() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        history.undo(&mut document);
        add(&mut history, &mut document, 100.0);
        // ルート直下に2本の枝がある
        assert_eq!(history.roots.len(), 2);
    }

    /// 木の形を (ID, 子) の入れ子で読む。undo で元の木に戻ったかを比べるのに使う。
    fn shape_of(document: &Document) -> String {
        fn node(n: &crate::document::Node, out: &mut String) {
            match n {
                crate::document::Node::Object(o) => out.push_str(&format!("{}", o.id.0)),
                crate::document::Node::Group(g) => {
                    out.push_str(&format!("{}[", g.id.0));
                    for c in &g.children {
                        node(c, out);
                        out.push(' ');
                    }
                    out.push(']');
                }
            }
        }
        let mut out = String::new();
        for layer in document.layers() {
            node(&crate::document::Node::Group(layer.clone()), &mut out);
        }
        out
    }

    /// layer = [a, g = [b, c], d]
    fn nested(document: &mut Document) -> [ObjectId; 5] {
        let mut layer = document.new_layer("layer0");
        let a = document.new_object(line_at(0.0), Style::default());
        let b = document.new_object(line_at(100.0), Style::default());
        let c = document.new_object(line_at(200.0), Style::default());
        let d = document.new_object(line_at(300.0), Style::default());
        let mut g = document.new_group(Rigid::IDENTITY);
        let ids = [a.id, b.id, c.id, d.id, g.id];
        g.push(b);
        g.push(c);
        layer.push(a);
        layer.push(g);
        layer.push(d);
        document.replace_layers(vec![layer]);
        ids
    }

    #[test]
    fn グループの中の削除と並び替えをundoすると元の木に戻る() {
        let (mut history, mut document) = (History::default(), Document::default());
        let [a, b, c, d, g] = nested(&mut document);
        let original = shape_of(&document);

        // グループの中の1つと外の1つを一度に消す。
        let placements = document.placements_for_delete(&[c, a]);
        history.push(Command::new(CommandKind::Delete(placements)), &mut document);
        assert_eq!(xs(&document), vec![100.0, 300.0]);
        // グループの中で並び替える。
        let moves = vec![Reposition {
            id: b,
            parent: g,
            from: 0,
            to: 0,
        }];
        history.push(Command::new(CommandKind::Reorder(moves)), &mut document);
        // 残りを消すとグループごと消える。
        let placements = document.placements_for_delete(&[b]);
        assert_eq!(placements[0].node.id(), g);
        history.push(Command::new(CommandKind::Delete(placements)), &mut document);
        assert_eq!(xs(&document), vec![300.0]);

        for _ in 0..3 {
            assert!(history.undo(&mut document));
        }
        assert_eq!(shape_of(&document), original);
        for _ in 0..3 {
            assert!(history.redo(&mut document));
        }
        assert_eq!(
            document.leaves().map(|l| l.id()).collect::<Vec<_>>(),
            vec![d]
        );
    }

    #[test]
    fn グループの中の並び替えはグループの中だけで戻る() {
        let (mut history, mut document) = (History::default(), Document::default());
        let [_, b, c, _, g] = nested(&mut document);
        let original = shape_of(&document);
        let moves = vec![
            Reposition {
                id: b,
                parent: g,
                from: 0,
                to: 1,
            },
            Reposition {
                id: c,
                parent: g,
                from: 1,
                to: 0,
            },
        ];
        history.push(Command::new(CommandKind::Reorder(moves)), &mut document);
        assert_eq!(xs(&document), vec![0.0, 200.0, 100.0, 300.0]);
        history.undo(&mut document);
        assert_eq!(shape_of(&document), original);
    }

    #[test]
    fn squash_sinceは控えから後のノードを一つにまとめる() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        let mark = history.mark();
        for x in [100.0, 200.0, 300.0] {
            add(&mut history, &mut document, x);
        }
        history.squash_since(mark);
        assert!(history.undo(&mut document));
        assert_eq!(xs(&document), vec![0.0], "控えから後の3つが1回で戻る");
        assert!(
            history.redo(&mut document),
            "まとめたノードが最後の枝なので辿れる"
        );
        assert_eq!(xs(&document), vec![0.0, 100.0, 200.0, 300.0]);
    }

    #[test]
    fn 記録中のsquash_sinceは溜めた編集の後ろだけをまとめる() {
        let (mut history, mut document) = (History::default(), Document::default());
        history.begin_group();
        add(&mut history, &mut document, 0.0);
        let mark = history.mark();
        add(&mut history, &mut document, 100.0);
        add(&mut history, &mut document, 200.0);
        history.squash_since(mark);
        // 記録中の undo はグループの中で1つずつ戻す。まとめた2つは1回で戻る。
        assert!(history.undo(&mut document));
        assert_eq!(xs(&document), vec![0.0]);
        history.end_group();
    }

    /// 枝の分かれた木。0 を根に、1 と 2 がそれぞれ 0 の子。
    ///
    /// ```text
    ///        0 (insert 0.0)
    ///       / \
    ///   1 (100) 2 (200)
    /// ```
    fn branched() -> (History, Document) {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        add(&mut history, &mut document, 100.0);
        history.undo(&mut document);
        add(&mut history, &mut document, 200.0);
        (history, document)
    }

    #[test]
    fn gotoは枝をまたいで移る() {
        let (mut history, mut document) = branched();
        assert_eq!(history.current(), Some(2));
        assert_eq!(xs(&document), vec![0.0, 200.0]);

        // 別の枝の 1 へ。共通の先祖 0 まで戻り、そこから 1 を適用する。
        assert_eq!(history.goto(Some(1), &mut document), Ok(()));
        assert_eq!(history.current(), Some(1));
        assert_eq!(xs(&document), vec![0.0, 100.0]);

        // 根へ。何も適用していない状態。
        assert_eq!(history.goto(None, &mut document), Ok(()));
        assert_eq!(history.current(), None);
        assert_eq!(xs(&document), Vec::<f64>::new());

        // 根からは 2 へ一気に進む。
        assert_eq!(history.goto(Some(2), &mut document), Ok(()));
        assert_eq!(xs(&document), vec![0.0, 200.0]);

        // 今の位置へは何もしない。
        assert_eq!(history.goto(Some(2), &mut document), Ok(()));
        assert_eq!(history.current(), Some(2));
        assert_eq!(xs(&document), vec![0.0, 200.0]);

        // 祖先へ戻る・子孫へ進む。
        assert_eq!(history.goto(Some(0), &mut document), Ok(()));
        assert_eq!(xs(&document), vec![0.0]);
        assert_eq!(history.goto(Some(2), &mut document), Ok(()));
        assert_eq!(xs(&document), vec![0.0, 200.0]);
    }

    #[test]
    fn gotoは木を変えない() {
        let (mut history, mut document) = branched();
        let (count, roots) = (history.node_count(), history.roots.clone());
        for target in [None, Some(0), Some(1), Some(2)] {
            history.goto(target, &mut document).unwrap();
        }
        assert_eq!(history.node_count(), count, "節は増えない");
        assert_eq!(history.roots, roots);
        assert_eq!(history.node_count(), 3);
        assert_eq!(history.node(0), Some((None, "insert")));
        assert_eq!(history.node(1), Some((Some(0), "insert")));
        assert_eq!(history.node(2), Some((Some(0), "insert")));
        assert_eq!(history.node(3), None, "範囲外");
    }

    #[test]
    fn gotoの知らない節はエラーで何も変わらない() {
        let (mut history, mut document) = branched();
        for bad in [3, 100] {
            assert_eq!(
                history.goto(Some(bad), &mut document),
                Err(GotoError::UnknownNode)
            );
            assert_eq!(history.current(), Some(2));
            assert_eq!(xs(&document), vec![0.0, 200.0]);
        }
    }

    #[test]
    fn gotoのあともundoとredoが動く() {
        let (mut history, mut document) = branched();
        history.goto(Some(1), &mut document).unwrap();
        assert_eq!(xs(&document), vec![0.0, 100.0]);
        // `u` は今の位置から 1 つ戻る。
        assert!(history.undo(&mut document));
        assert_eq!(xs(&document), vec![0.0]);
        // redo は最新の枝 (2) を辿るので、100.0 ではなく 200.0 が戻る。
        assert!(history.redo(&mut document));
        assert_eq!(history.current(), Some(2));
        assert_eq!(xs(&document), vec![0.0, 200.0]);
    }

    #[test]
    fn gotoは未保存の判定に反映される() {
        let (mut history, mut document) = branched();
        // 0 を適用した状態で保存したとする。
        history.goto(Some(0), &mut document).unwrap();
        history.mark_saved();
        assert!(!history.is_modified());

        history.goto(Some(1), &mut document).unwrap();
        assert!(history.is_modified());
        history.goto(Some(0), &mut document).unwrap();
        assert!(!history.is_modified(), "保存した節へ戻れば未保存ではない");
        history.goto(None, &mut document).unwrap();
        assert!(history.is_modified(), "保存より前へ戻ると未保存");
        // 別の枝でも、保存した節そのものなら未保存ではない。
        history.goto(Some(2), &mut document).unwrap();
        assert!(history.is_modified());
        history.goto(Some(0), &mut document).unwrap();
        assert!(!history.is_modified());
    }

    #[test]
    fn 記録中のgotoは溜めた編集があると移れない() {
        let (mut history, mut document) = branched();
        history.begin_group();
        add(&mut history, &mut document, 300.0);
        add(&mut history, &mut document, 350.0);
        assert_eq!(
            history.goto(Some(1), &mut document),
            Err(GotoError::Recording)
        );
        // 今の位置へでも、溜めた編集の分だけ節の状態から進んでいるので移れない。
        assert_eq!(
            history.goto(Some(2), &mut document),
            Err(GotoError::Recording)
        );
        assert_eq!(history.current(), Some(2), "移れていない");
        assert_eq!(
            xs(&document),
            vec![0.0, 200.0, 300.0, 350.0],
            "ドキュメントも同じ"
        );
        history.end_group();
        assert_eq!(history.node(3), Some((Some(2), "group")));

        // 何も溜めていないときは、グループの行き先を変えられる。
        history.begin_group();
        assert_eq!(history.goto(Some(1), &mut document), Ok(()));
        assert_eq!(xs(&document), vec![0.0, 100.0]);
        // そのあとに編集すれば、移った先の子としてまとまる。
        add(&mut history, &mut document, 300.0);
        add(&mut history, &mut document, 400.0);
        history.end_group();
        assert_eq!(history.node(4), Some((Some(1), "group")));
        assert_eq!(xs(&document), vec![0.0, 100.0, 300.0, 400.0]);
        assert!(history.undo(&mut document));
        assert_eq!(xs(&document), vec![0.0, 100.0]);
    }

    #[test]
    fn 空の記録の始まりで保存していればgotoのあとも判定は正しい() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        history.mark_saved();
        add(&mut history, &mut document, 100.0);
        history.begin_group();
        // 何も溜まっていないうちの保存は、今の位置の状態。
        history.mark_saved();
        assert!(!history.is_modified());
        history.goto(Some(0), &mut document).unwrap();
        history.end_group();
        assert!(
            history.is_modified(),
            "保存した状態 (1) とは違う位置 (0) にいる"
        );
        history.goto(Some(1), &mut document).unwrap();
        assert!(!history.is_modified());
    }

    #[test]
    fn 節の種類の名前は編集の種類ごとに決まる() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        let layer = document.active_layer();
        let state = document.layer_state(layer).unwrap();
        let canvas = document.canvas;
        let kinds = [
            // 消す対象の居場所は先に作っておく (push はドキュメントを変えるので)。
            CommandKind::Delete(document.placements_for_delete(&[id_at(&document, 0)])),
            CommandKind::Replace {
                before: Vec::new(),
                after: Vec::new(),
            },
            CommandKind::Reorder(Vec::new()),
            CommandKind::Resize {
                from: canvas,
                to: canvas,
            },
            CommandKind::Background {
                before: None,
                after: None,
            },
            CommandKind::Layer {
                id: layer,
                before: state.clone(),
                after: state,
            },
        ];
        for kind in kinds {
            history.push(Command::new(kind), &mut document);
        }
        history.begin_group();
        add(&mut history, &mut document, 100.0);
        add(&mut history, &mut document, 200.0);
        history.end_group();

        let labels: Vec<&str> = (0..history.node_count())
            .map(|index| history.node(index).unwrap().1)
            .collect();
        assert_eq!(
            labels,
            [
                "insert",
                "delete",
                "replace",
                "reorder",
                "resize",
                "background",
                "layer",
                "group"
            ]
        );
    }
}
