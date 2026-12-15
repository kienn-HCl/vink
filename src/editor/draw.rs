//! ドローモード (§4.2)。確定した点の列から図形を組み立てる。

use super::*;
use crate::history::HistoryMark;

/// ドローモード中だけ存在する状態 (§4.2、頂点方式)。
///
/// hjkl は移動だけで線を確定せず、`Space` を押した位置が頂点になる。
/// ドローモードの作図状態 (§4.2)。
///
/// 確定した点の列と、各点をどう確定したかだけを持つ。図形もプレビューもここから
/// 導出するので、取り消しは末尾を落とすだけで済む。
#[derive(Debug, Clone)]
pub(super) struct DrawState {
    /// 確定した点。先頭は `i` を押した位置、または `Enter` で区切った位置。
    pub(super) points: Vec<Point>,
    /// `steps[i]` は `points[i]` から `points[i + 1]` を確定したときの種類。
    /// 長さは常に `points.len() - 1`。
    pub(super) steps: Vec<DrawKind>,
    /// 次に確定するものの種類。`P` `R` `E` で変える。明示的に変えるまで続く。
    pub(super) kind: DrawKind,
    /// `i` から今までに (`Enter` の区切りをまたいで) 確定したオブジェクト。`ESC` で
    /// 2つ以上あれば1つのグループに束ねる (§4.2)。
    pub(super) made: Vec<ObjectId>,
    /// `o` で入った作図で、まだ新しいレイヤーを作っていない。最初に何かを確定するときに
    /// 作る。何も描かずに抜ければ、空のレイヤーは残らない (§4.2)。
    pub(super) open_layer: bool,
    /// `i` (または `o`) を押したときの履歴の位置。`ESC` で、ここから後の編集を1つの
    /// undo 単位にまとめる (§4.2。vim の挿入と同じ)。
    pub(super) undo_mark: HistoryMark,
}

/// 2点を対角とする外接矩形から図形を作る。潰れているあいだは `None`。
pub(super) fn shape_between(kind: DrawKind, from: Point, to: Point) -> Option<Shape> {
    let bounds = Rect::from_points(from, to);
    if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return None;
    }
    match kind {
        // パスは1本の線分としては図形にせず、続きの点と繋げて1本のパスにする。
        DrawKind::Path => None,
        DrawKind::Rect => Some(Shape::rect(bounds)),
        DrawKind::Ellipse => Some(Shape::Ellipse(Ellipse::new(
            bounds.center(),
            Vec2::new(bounds.width() / 2.0, bounds.height() / 2.0),
            0.0,
        ))),
    }
}

impl DrawState {
    fn new(start: Point, undo_mark: HistoryMark) -> Self {
        Self {
            points: vec![start],
            steps: Vec::new(),
            kind: DrawKind::Path,
            made: Vec::new(),
            open_layer: false,
            undo_mark,
        }
    }

    /// 直前に確定した点。ここからカーソルまでが次の候補になる。
    fn last(&self) -> Option<Point> {
        self.points.last().copied()
    }

    /// 確定済みのぶんから図形を組み立てる。
    ///
    /// 続いたパスの区間は1本にまとめ、矩形や楕円はそこで区切って別の図形にする。
    fn shapes(&self) -> Vec<Shape> {
        let mut shapes = Vec::new();
        let mut polyline: Vec<Point> = self.points.first().copied().into_iter().collect();
        let flush = |polyline: &mut Vec<Point>, shapes: &mut Vec<Shape>| {
            if polyline.len() >= 2 {
                let mut path = BezPath::new();
                path.move_to(polyline[0]);
                for point in &polyline[1..] {
                    path.line_to(*point);
                }
                shapes.push(Shape::Path(path));
            }
            polyline.clear();
        };
        for (i, kind) in self.steps.iter().enumerate() {
            let (from, to) = (self.points[i], self.points[i + 1]);
            match kind {
                DrawKind::Path => polyline.push(to),
                _ => {
                    flush(&mut polyline, &mut shapes);
                    if let Some(shape) = shape_between(*kind, from, to) {
                        shapes.push(shape);
                    }
                    polyline.push(to);
                }
            }
        }
        flush(&mut polyline, &mut shapes);
        shapes
    }
}

impl Editor {
    /// 確定済みの図形。まだドキュメントには入っていないので、描画だけする。
    pub fn drawing_shapes(&self) -> Vec<Shape> {
        self.draw().map(DrawState::shapes).unwrap_or_default()
    }

    /// うっすら出す候補 (直前の確定点からカーソルまで)。ドローモード中のみ。
    ///
    /// パスなら線分、矩形と楕円なら対角で決まる図形。潰れているあいだは何も返さない。
    pub fn drawing_preview(&self) -> Option<Shape> {
        let draw = self.draw()?;
        let last = draw.last()?;
        match draw.kind {
            DrawKind::Path => (last != self.cursor).then(|| {
                let mut path = BezPath::new();
                path.move_to(last);
                path.line_to(self.cursor);
                Shape::Path(path)
            }),
            kind => shape_between(kind, last, self.cursor),
        }
    }

    /// 作図中に、次に確定するものの種類と候補の大きさをステータスラインへ出す (§6)。
    pub fn draw_label(&self) -> Option<String> {
        let draw = self.draw()?;
        let last = draw.last()?;
        let offset = self.cursor - last;
        Some(format!(
            "{} {}x{}",
            draw.kind.label(),
            offset.x.abs().round() as i64,
            offset.y.abs().round() as i64
        ))
    }

    /// `i` — カーソル位置を最初の確定点として描き始める。
    pub(super) fn start_path(&mut self) {
        self.state = ModeState::Draw(DrawState::new(self.cursor, self.history.mark()));
    }

    /// `o` — 新しいレイヤーを作ってそこから描き始める (§4.2)。
    ///
    /// レイヤーは今のレイヤーのすぐ上に、最初に何かを確定したときに作る。
    pub(super) fn start_path_on_new_layer(&mut self) {
        let mut draw = DrawState::new(self.cursor, self.history.mark());
        draw.open_layer = true;
        self.state = ModeState::Draw(draw);
    }

    /// `P` `R` `E` — 次に確定するものの種類を変える。点は置かない。
    pub(super) fn set_draw_kind(&mut self, kind: DrawKind) {
        if let Some(draw) = self.draw_mut() {
            draw.kind = kind;
        }
    }

    /// `Space` — いまの候補を確定する。
    ///
    /// パスなら線が伸び、矩形や楕円ならそこで区切られて次の始点になる。潰れた候補
    /// (カーソルが直前の確定点と重なる、あるいは矩形の幅か高さが 0) は確定しない。
    pub(super) fn place_vertex(&mut self) {
        let cursor = self.cursor;
        let Some(draw) = self.draw_mut() else {
            return;
        };
        let Some(last) = draw.last() else {
            // 始点まで消したあとの打ち直し。ここが新しい始点になる。
            draw.points.push(cursor);
            return;
        };
        let acceptable = match draw.kind {
            DrawKind::Path => last != cursor,
            // 対角で決まる図形は、どちらかの辺が 0 だと形にならない。
            _ => (last.x - cursor.x).abs() > 0.0 && (last.y - cursor.y).abs() > 0.0,
        };
        if !acceptable {
            return;
        }
        draw.steps.push(draw.kind);
        draw.points.push(cursor);
    }

    /// `Backspace` — 直前の確定を取り消す。カーソルは動かさない。
    ///
    /// 種類によらず「直前の `Space` を無かったことにする」で揃えている。パスなら
    /// 頂点が1つ消え、矩形や楕円なら直前に確定した図形が消えてその前の確定点へ戻る。
    /// 種類の切り替えは対象にしない。戻したければ `P` を押す。
    pub(super) fn undo_vertex(&mut self) {
        let Some(draw) = self.draw_mut() else {
            return;
        };
        draw.points.pop();
        draw.steps.pop();
    }

    /// 確定済みのぶんをドキュメントへ入れる。
    ///
    /// 一度の区切りで複数の図形ができるので、まとめて1つの undo 単位にする。
    /// 作図を終える。ドローモードでなければ `None`。モードはノーマルになる。
    pub(super) fn take_draw(&mut self) -> Option<DrawState> {
        match std::mem::replace(&mut self.state, ModeState::Normal) {
            ModeState::Draw(draw) => Some(draw),
            other => {
                self.state = other;
                None
            }
        }
    }

    /// 確定済みのぶんをドキュメントへ入れ、作ったオブジェクトの ID を返す。
    ///
    /// `o` で入った作図なら、最初に確定するときに今のレイヤーのすぐ上へ新しいレイヤーを作り、
    /// そこへ入れる。レイヤーを作るのと最初の確定は同じ undo 単位。
    pub(super) fn commit_path(&mut self, draw: &mut DrawState) -> Vec<ObjectId> {
        let shapes = draw.shapes();
        if shapes.is_empty() {
            return Vec::new();
        }
        if std::mem::take(&mut draw.open_layer) {
            let placement = self.document.new_layer_placement();
            self.history.push(
                EditCommand::new(CommandKind::Insert(vec![placement])),
                &mut self.document,
            );
        }
        let nodes: Vec<Node> = shapes
            .into_iter()
            .map(|shape| self.document.new_object(shape, self.default_style).into())
            .collect();
        let ids = nodes.iter().map(Node::id).collect();
        let placements = self.document.append_placements(nodes);
        self.history.push(
            EditCommand::new(CommandKind::Insert(placements)),
            &mut self.document,
        );
        ids
    }

    /// `ESC` — 確定してノーマルモードへ戻る。未確定の候補は破棄する。
    ///
    /// `i` からの一回の作図で2つ以上できていれば、1つのグループに束ねる (§4.2)。1つなら
    /// 素の図形のまま。`i` から `ESC` までの編集 (区切りごとの確定と束ねること) を1つの
    /// undo 単位にまとめるので、`u` 1回で作図を始める前に戻る (vim の挿入と同じ)。
    pub(super) fn finish_path(&mut self) {
        let Some(mut draw) = self.take_draw() else {
            return;
        };
        self.history.begin_group();
        let mut made = draw.made.clone();
        made.extend(self.commit_path(&mut draw));
        // 作図中に設定ファイルの割り当てから消されたものは数えない。
        made.retain(|&id| self.document.contains(id));
        if made.len() >= 2 {
            // 作ったものは今のレイヤーの末尾に並んでいるので、レイヤーをまたぐことはない。
            let _ = self.group_objects(&made);
        }
        self.history.end_group();
        self.history.squash_since(draw.undo_mark);
    }

    /// `Enter` — ここで区切る。候補を捨て、カーソル位置を新しい確定点にする。
    ///
    /// 種類は引き継ぐ。矩形を並べて描いている途中で離れた位置へ移りたい場合に、
    /// 種類まで戻ると押し直しが要るため。
    pub(super) fn finish_and_continue(&mut self) {
        let Some(mut draw) = self.take_draw() else {
            return;
        };
        let kind = draw.kind;
        let mut made = draw.made.clone();
        self.history.begin_group();
        made.extend(self.commit_path(&mut draw));
        self.history.end_group();
        self.start_path();
        self.set_draw_kind(kind);
        if let Some(next) = self.draw_mut() {
            next.made = made;
            next.open_layer = draw.open_layer;
            next.undo_mark = draw.undo_mark;
        }
    }
}
