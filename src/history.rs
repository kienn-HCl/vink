//! 編集コマンドと undoツリー (仕様書 §3.1)。
//!
//! すべての編集はコマンドとして表現し、undo/redo はその逆適用と再適用で行う。
//! 履歴は線形ではなく木になっている。undo してから別の編集をすると枝が分かれ、
//! 古い枝も残る。分岐を辿る操作 (§8 の履歴リプレイ) はまだ無く、`u` / `<C-r>` は
//! 最新の枝だけを行き来する。

use std::time::SystemTime;

use kurbo::Size;

use crate::document::{Document, Object, Placement, Reposition};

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
    /// オブジェクトの追加。逆適用すると削除になる。
    Insert(Vec<Placement>),
    /// オブジェクトの削除。逆適用すると元の位置へ戻る。
    Delete(Vec<Placement>),
    /// オブジェクトを丸ごと差し替える。変形 (§4.1 の `m` `s` `r`) とスタイルの変更
    /// (§4.4 の `:fill` `:stroke`) はこれで表す。
    ///
    /// 変える前と後のスナップショットを ObjectId で差し替えるだけなので、逆適用は
    /// 必ず元の姿に戻る。逆行列で戻す形だと、倍率 0 で特異になり、せん断でパスへ
    /// 降格した矩形も矩形へ戻らない (§9)。並び順は変えない。
    Replace {
        before: Vec<Object>,
        after: Vec<Object>,
    },
    /// 同じ親の中での並び替え (§4.1 の `>` `<`)。z順が変わる。
    ///
    /// `Insert` / `Delete` と同じく居場所 (親と並び順) を持ち、逆適用で移動前の位置へ
    /// 差し戻すので、元の並びに必ず戻る。中身は変えない。
    Reorder(Vec<Reposition>),
    /// キャンバスサイズの変更 (§4.4 の `:resize`)。
    Resize { from: Size, to: Size },
    /// 複数の編集をまとめて1つの undo 単位にしたもの (§3.1)。
    ///
    /// マクロ再生のように、一度の打鍵が内部で何度も編集を起こす場合に使う。
    /// 逆適用は逆順に行う。
    Group(Vec<Command>),
}

fn replace_all(document: &mut Document, objects: &[Object]) {
    for object in objects {
        document.replace_object(object);
    }
}

/// 差し込みは並び順の昇順に行う。降順だと後続の位置がずれる。
fn insert_all(document: &mut Document, placements: &[Placement]) {
    let mut sorted: Vec<&Placement> = placements.iter().collect();
    sorted.sort_by_key(|p| (p.layer, p.index));
    for placement in sorted {
        document.insert_placement(placement);
    }
}

/// 取り除くのは降順。昇順だと先に消したぶんだけ後続の位置がずれる。
fn remove_all(document: &mut Document, placements: &[Placement]) {
    let mut sorted: Vec<&Placement> = placements.iter().collect();
    sorted.sort_by_key(|p| (p.layer, p.index));
    for placement in sorted.into_iter().rev() {
        document.take_by_id(placement.object.id);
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
            let object = document.take_by_id(m.id)?.object;
            Some(Placement {
                layer: m.parent,
                index: index(m),
                object,
            })
        })
        .collect();
    taken.sort_by_key(|p| (p.layer, p.index));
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Reposition, Shape, Style};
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
        let placement = document.append_placement(object);
        history.push(Command::new(CommandKind::Insert(vec![placement])), document);
    }

    /// z順 index のオブジェクトを消すコマンドを積む。
    fn remove(history: &mut History, document: &mut Document, z: usize) {
        let placement = document.placement_at_z(z).unwrap();
        history.push(Command::new(CommandKind::Delete(vec![placement])), document);
    }

    fn xs(document: &Document) -> Vec<f64> {
        document
            .objects_in_z_order()
            .map(|o| o.bounding_box().x0)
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
        let id = |z: usize, document: &Document| document.object_at_z(z).unwrap().id;
        // 0番目を3つ前へ、4番目を2つ後ろへ。動かないものの相対順は保たれる。
        let moves = vec![
            Reposition {
                id: id(0, &document),
                parent: 0,
                from: 0,
                to: 3,
            },
            Reposition {
                id: id(4, &document),
                parent: 0,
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
        let placements: Vec<_> = [1, 2]
            .iter()
            .map(|&z| document.placement_at_z(z).unwrap())
            .collect();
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
        let before = document.object_at_z(0).unwrap().clone();
        // 矩形を潰したような、逆変換では戻せない形に差し替える。
        let mut after = before.clone();
        after.shape = Shape::rect(kurbo::Rect::new(5.0, 5.0, 5.0, 5.0));
        history.push(
            Command::new(CommandKind::Replace {
                before: vec![before.clone()],
                after: vec![after.clone()],
            }),
            &mut document,
        );
        assert_eq!(document.object_at_z(0).unwrap().shape, after.shape);

        history.undo(&mut document);
        assert_eq!(document.object_at_z(0).unwrap().shape, before.shape);
        history.redo(&mut document);
        assert_eq!(document.object_at_z(0).unwrap().shape, after.shape);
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
}
