//! 編集コマンドと undoツリー (仕様書 §3.1)。
//!
//! すべての編集はコマンドとして表現し、undo/redo はその逆適用と再適用で行う。
//! 履歴は線形ではなく木になっている。undo してから別の編集をすると枝が分かれ、
//! 古い枝も残る。分岐を辿る操作 (§8 の履歴リプレイ) はまだ無く、`u` / `<C-r>` は
//! 最新の枝だけを行き来する。

use std::time::SystemTime;

use vello::kurbo::{Affine, Size};

use crate::document::{Document, ObjectId, Placement};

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
            CommandKind::Transform { targets, affine } => {
                transform_all(document, targets, *affine);
            }
            CommandKind::Resize { to, .. } => document.set_canvas(*to),
        }
    }

    fn revert(&self, document: &mut Document) {
        match &self.kind {
            CommandKind::Insert(placements) => remove_all(document, placements),
            CommandKind::Delete(placements) => insert_all(document, placements),
            CommandKind::Transform { targets, affine } => {
                transform_all(document, targets, affine.inverse());
            }
            CommandKind::Resize { from, .. } => document.set_canvas(*from),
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
    /// オブジェクトの変形 (§4.1 の `m` `s` `r`)。逆適用は逆行列。
    Transform {
        targets: Vec<ObjectId>,
        affine: Affine,
    },
    /// キャンバスサイズの変更 (§4.4 の `:resize`)。
    Resize { from: Size, to: Size },
}

fn transform_all(document: &mut Document, targets: &[ObjectId], affine: Affine) {
    for &id in targets {
        document.transform_object(id, affine);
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

#[derive(Debug, Clone)]
struct Node {
    command: Command,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// undoツリー (§3.1)。
#[derive(Debug, Clone, Default)]
pub struct History {
    nodes: Vec<Node>,
    /// ルート直下の枝。まだ何も編集していない状態からの分岐。
    roots: Vec<usize>,
    /// 現在位置。`None` は「何も適用していない」状態。
    current: Option<usize>,
}

impl History {
    /// コマンドを適用し、現在位置の子として積む。
    pub fn push(&mut self, command: Command, document: &mut Document) {
        command.apply(document);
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
    pub fn undo(&mut self, document: &mut Document) -> bool {
        let Some(index) = self.current else {
            return false;
        };
        self.nodes[index].command.revert(document);
        self.current = self.nodes[index].parent;
        true
    }

    /// 最新の枝へ1つ進んで再適用する。進めたら true。
    pub fn redo(&mut self, document: &mut Document) -> bool {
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
    use crate::document::{Shape, Style};
    use vello::kurbo::{BezPath, Point};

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
    fn 古い枝も木に残っている() {
        let (mut history, mut document) = (History::default(), Document::default());
        add(&mut history, &mut document, 0.0);
        history.undo(&mut document);
        add(&mut history, &mut document, 100.0);
        // ルート直下に2本の枝がある
        assert_eq!(history.roots.len(), 2);
    }
}
