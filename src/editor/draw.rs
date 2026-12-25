//! ドローモード (§4.2)。確定した点の列から図形を組み立てる。

use super::*;
use crate::document::Placement;
use crate::history::HistoryMark;
use kurbo::PathEl;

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
    /// `a` で入った作図で、始点から続けて描いたパスを継ぎ足す既にあるパス (§4.2)。
    /// 最初の確定で使い切る。`Enter` で区切ったあとや、始点を取り消したあとは無い。
    extend: Option<Extend>,
    /// `c` で入った作図で、消した図形の代わりに描くものの置き場所とスタイル (§4.2)。
    /// `Enter` で区切っても引き継ぐ。
    replace: Option<Replacement>,
}

/// `a` の継ぎ足し先。
#[derive(Debug, Clone, Copy)]
struct Extend {
    id: ObjectId,
    style: Style,
}

/// `c` で消した図形の居場所とスタイル。描いたものはここへ並べて入れる。
#[derive(Debug, Clone, Copy)]
struct Replacement {
    parent: ObjectId,
    /// 次に入れる位置 (親の中の位置)。入れるたびに進める。
    index: usize,
    /// 親の座標系からキャンバス座標への変換。
    frame: Affine,
    style: Style,
}

/// 2点を対角とする外接矩形から図形を作る。潰れているあいだは `None`。
pub(super) fn shape_between(kind: DrawKind, from: Point, to: Point) -> Option<Shape> {
    let bounds = Rect::from_points(from, to);
    if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return None;
    }
    match kind {
        // パスと曲線は1本の区間としては図形にせず、続きの点と繋げて1本のパスにする。
        DrawKind::Path | DrawKind::Curve => None,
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
            extend: None,
            replace: None,
        }
    }

    /// 始点から続けてパスか曲線として確定した区間の点と種類 (`a` の継ぎ足しに使う)。
    /// 継ぎ足し先が無いか、まだ1区間も確定していなければ `None`。
    fn extension(&self) -> Option<(&[Point], &[DrawKind])> {
        self.extend?;
        let n = self.steps.iter().take_while(|kind| kind.is_line()).count();
        (n > 0).then(|| (&self.points[..=n], &self.steps[..n]))
    }

    /// 次に曲線を確定したら加わる点。曲線は前後の点で曲がり方が決まるので、候補を見せるあいだは
    /// カーソルを次の点とみなして直前の区間を描く。
    fn next_curve_point(&self, cursor: Point) -> Option<Point> {
        (self.kind == DrawKind::Curve && self.last() != Some(cursor)).then_some(cursor)
    }

    /// 直前に確定した点。ここからカーソルまでが次の候補になる。
    fn last(&self) -> Option<Point> {
        self.points.last().copied()
    }

    /// 確定済みのぶんから図形を組み立てる。
    ///
    /// 続いたパスと曲線の区間は1本にまとめ、矩形や楕円はそこで区切って別の図形にする。
    /// `next` は末尾の曲線の曲がり方を決める次の点 ([`DrawState::next_curve_point`])。
    fn shapes(&self, next: Option<Point>) -> Vec<Shape> {
        // 継ぎ足すぶんは新しい図形にしない。
        let skip = self.extension().map_or(0, |(points, _)| points.len() - 1);
        shapes_of(&self.points[skip..], &self.steps[skip..], next)
    }

    /// 確定していない作図があるか。`i` で置いた始点だけなら、まだ何も描いていない。
    pub(super) fn has_uncommitted(&self) -> bool {
        self.points.len() > 1 || !self.made.is_empty()
    }

    /// 次に確定するものを描くペン。`c` なら消した図形のスタイル。
    fn pen(&self, default: Style) -> Style {
        self.replace.map_or(default, |replace| replace.style)
    }
}

/// 確定した点の列と各区間の種類から図形を組み立てる ([`DrawState::shapes`])。
fn shapes_of(points: &[Point], steps: &[DrawKind], next: Option<Point>) -> Vec<Shape> {
    let mut shapes = Vec::new();
    // いま繋いでいるパスの始まり (点の位置)。
    let mut start = 0;
    let flush = |start: usize, end: usize, next: Option<Point>, shapes: &mut Vec<Shape>| {
        if end > start {
            let mut path = BezPath::new();
            path.move_to(points[start]);
            append_segments(&mut path, &points[start..=end], &steps[start..end], next);
            shapes.push(Shape::Path(path));
        }
    };
    for (i, kind) in steps.iter().enumerate() {
        if kind.is_line() {
            continue;
        }
        flush(start, i, None, &mut shapes);
        if let Some(shape) = shape_between(*kind, points[i], points[i + 1]) {
            shapes.push(shape);
        }
        start = i + 1;
    }
    flush(start, steps.len(), next, &mut shapes);
    shapes
}

/// `path` の今の点 (`points[0]`) から、`points` の残りを `steps` の種類 (パスか曲線) で繋ぐ。
///
/// 曲線の区間は、続いた曲線の点をすべて通るなめらかな線 (Catmull-Rom を3次ベジェに直したもの)
/// にする。区間 `p1 → p2` の制御点は前後の点 `p0` `p3` から `p1 + (p2 - p0) / 6` と
/// `p2 - (p3 - p1) / 6`。曲線の続きの端では、前後の点の代わりに区間を延ばした点を使う
/// (端は区間の向きに出る。直線との継ぎ目は角になる)。`next` は末尾の区間の後ろに続く点。
/// 前後とも端の曲線の区間 (1区間だけの曲線) は直線と同じ形なので、直線にする。
fn append_segments(path: &mut BezPath, points: &[Point], steps: &[DrawKind], next: Option<Point>) {
    let is_curve = |i: usize| steps.get(i) == Some(&DrawKind::Curve);
    for (i, kind) in steps.iter().enumerate() {
        let (p1, p2) = (points[i], points[i + 1]);
        let before = (i > 0 && is_curve(i - 1)).then(|| points[i - 1]);
        let after = if i + 1 == steps.len() {
            next
        } else {
            is_curve(i + 1).then(|| points[i + 2])
        };
        match (kind, before, after) {
            (DrawKind::Curve, None, None) | (DrawKind::Path, _, _) => path.line_to(p2),
            (_, before, after) => {
                let p0 = before.unwrap_or(p1 - (p2 - p1));
                let p3 = after.unwrap_or(p2 + (p2 - p1));
                path.curve_to(p1 + (p2 - p0) / 6.0, p2 - (p3 - p1) / 6.0, p2);
            }
        }
    }
}

impl Editor {
    /// 確定済みの図形。まだドキュメントには入っていないので、描画だけする。
    /// `a` で継ぎ足すぶんは含まない ([`Editor::drawing_pieces`])。
    #[cfg(test)]
    pub fn drawing_shapes(&self) -> Vec<Shape> {
        self.draw()
            .map(|draw| draw.shapes(draw.next_curve_point(self.cursor)))
            .unwrap_or_default()
    }

    /// 確定済みのものを、描くスタイルと組にして返す (描画用)。`a` で継ぎ足すぶんは継ぎ足し先の
    /// スタイルで、`c` なら消した図形のスタイルで、ほかはペンで描く。
    pub fn drawing_pieces(&self) -> Vec<(Shape, Style)> {
        let Some(draw) = self.draw() else {
            return Vec::new();
        };
        let mut pieces = Vec::new();
        // 継ぎ足し先は描かずにおき (`extending_target`)、継ぎ足した姿をここで描く。
        let next = draw.next_curve_point(self.cursor);
        if let Some(extend) = draw.extend {
            let (points, steps) = draw.extension().unwrap_or((&[], &[]));
            // 続きに矩形や楕円があれば、継ぎ足す区間の後ろには何も続かない。
            let next = if steps.len() == draw.steps.len() {
                next
            } else {
                None
            };
            if let Some(path) = self.extended_path(extend.id, points, steps, next) {
                pieces.push((Shape::Path(path), extend.style));
            }
        }
        let pen = draw.pen(self.default_style);
        pieces.extend(draw.shapes(next).into_iter().map(|shape| (shape, pen)));
        pieces
    }

    /// `a` で継ぎ足しているあいだ、描かずにおく継ぎ足し先のパス。
    pub fn extending_target(&self) -> Option<ObjectId> {
        let id = self.draw()?.extend?.id;
        self.document.contains(id).then_some(id)
    }

    /// 継ぎ足し先のパスに `points` (キャンバス座標。先頭は継ぎ足し先の末尾) の2点目以降を
    /// `steps` の種類で繋いだキャンバス座標のパス。
    fn extended_path(
        &self,
        id: ObjectId,
        points: &[Point],
        steps: &[DrawKind],
        next: Option<Point>,
    ) -> Option<BezPath> {
        let leaf = self.document.leaf(id)?;
        let Shape::Path(path) = &leaf.object.shape else {
            return None;
        };
        let mut path = path.clone();
        path.apply_affine(leaf.world());
        if !points.is_empty() {
            append_segments(&mut path, points, steps, next);
        }
        Some(path)
    }

    /// 候補を描くスタイル。`a` で始点から続けてパスを描いているあいだは継ぎ足し先のもの。
    pub fn drawing_pen(&self) -> Style {
        let Some(draw) = self.draw() else {
            return self.default_style;
        };
        match draw.extend {
            Some(extend) if draw.kind.is_line() && draw.steps.iter().all(|kind| kind.is_line()) => {
                extend.style
            }
            _ => draw.pen(self.default_style),
        }
    }

    /// うっすら出す候補 (直前の確定点からカーソルまで)。ドローモード中のみ。
    ///
    /// パスなら線分、矩形と楕円なら対角で決まる図形。潰れているあいだは何も返さない。
    pub fn drawing_preview(&self) -> Option<Shape> {
        let draw = self.draw()?;
        let last = draw.last()?;
        match draw.kind {
            kind @ (DrawKind::Path | DrawKind::Curve) => (last != self.cursor).then(|| {
                // 直前が曲線なら、その前の点から続けて曲げる。
                let n = draw.points.len();
                let before = draw.steps.last() == Some(&DrawKind::Curve);
                let (points, steps) = if before {
                    (
                        vec![draw.points[n - 2], last, self.cursor],
                        vec![DrawKind::Curve, kind],
                    )
                } else {
                    (vec![last, self.cursor], vec![kind])
                };
                let mut path = BezPath::new();
                path.move_to(points[0]);
                append_segments(&mut path, &points, &steps, None);
                // 前の区間は確定済みとして描くので、候補には最後の区間だけを出す。
                if before {
                    let elements = path.elements();
                    path = BezPath::from_vec(vec![PathEl::MoveTo(last), elements[2]]);
                }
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

    /// `a` — 開いたパスの末尾から描き足す (§4.2)。カーソルを末尾へ移してドローモードに入り、
    /// 末尾から続けてパスとして確定したぶんは同じパスに繋がる。
    pub(super) fn start_extending(&mut self, id: ObjectId) -> RunResult {
        let Some(leaf) = self.document.leaf(id) else {
            return Err("no object under the cursor".into());
        };
        let Shape::Path(path) = &leaf.object.shape else {
            return Err("a works on an open path or a text".into());
        };
        if matches!(path.elements().last(), Some(PathEl::ClosePath) | None) {
            return Err("the path is closed".into());
        }
        // 途中で `R` `E` に変えたものや `Enter` の先は `i` と同じく今のレイヤーへ入るので、
        // `i` と同じく今のレイヤーが隠れているかロックされていれば入らない (§4.2)。
        self.ensure_layer_editable(self.document.active_layer())?;
        let end = leaf.end_point();
        let style = leaf.object.style;
        self.consume_selection();
        self.cursor = end;
        let mut draw = DrawState::new(end, self.history.mark());
        draw.extend = Some(Extend { id, style });
        self.state = ModeState::Draw(draw);
        DONE
    }

    /// `c` — 図形を消し、その始点から描き直す (§4.2)。描いたものは消した図形のスタイルで、
    /// 消した図形の居場所 (重なり順とグループ) に入る。消すことから `ESC` までが1つの undo 単位。
    pub(super) fn start_redrawing(&mut self, id: ObjectId) -> RunResult {
        let Some(leaf) = self.document.leaf(id) else {
            return Err("c works on a single path, shape or text".into());
        };
        if !matches!(
            leaf.object.shape,
            Shape::Path(_) | Shape::Rect(_) | Shape::Ellipse(_)
        ) {
            return Err("c works on a single path, shape or text".into());
        }
        let (Some((parent, index)), Some(frame)) =
            (self.document.location(id), self.document.parent_world(id))
        else {
            return Err("no object under the cursor".into());
        };
        let start = leaf.anchor();
        let style = leaf.object.style;
        let node = Node::Object(leaf.object.clone());
        let undo_mark = self.history.mark();
        self.consume_selection();
        // 消した図形の入っていたグループは、空になってもここでは消さない (描いたものを戻す先)。
        self.history.push(
            EditCommand::new(CommandKind::Delete(vec![Placement {
                parent,
                index,
                node,
            }])),
            &mut self.document,
        );
        self.cursor = start;
        let mut draw = DrawState::new(start, undo_mark);
        draw.replace = Some(Replacement {
            parent,
            index,
            frame,
            style,
        });
        self.state = ModeState::Draw(draw);
        DONE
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
            DrawKind::Path | DrawKind::Curve => last != cursor,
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
        // 始点 (継ぎ足し先の末尾) まで消したら、打ち直した点からは継ぎ足さない。
        if draw.points.is_empty() {
            draw.extend = None;
        }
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
    /// そこへ入れる。レイヤーを作るのと最初の確定は同じ undo 単位。`a` で入った作図なら、
    /// 始点から続けて描いたパスは新しく作らず継ぎ足し先へ繋ぐ (作ったものには数えない)。
    /// `c` で入った作図なら、消した図形のスタイルで消した図形の居場所へ入れる。
    pub(super) fn commit_path(&mut self, draw: &mut DrawState) -> Vec<ObjectId> {
        // 作図中に継ぎ足し先が消えていたら (設定ファイルの割り当てなど)、新しいパスにする。
        if draw
            .extend
            .is_some_and(|extend| !self.document.contains(extend.id))
        {
            draw.extend = None;
        }
        if let Some(extend) = draw.extend
            && let Some((points, steps)) = draw.extension()
        {
            let (points, steps) = (points.to_vec(), steps.to_vec());
            self.extend_path(extend.id, &points, &steps);
        }
        let shapes = draw.shapes(None);
        draw.extend = None;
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
        let style = draw.pen(self.default_style);
        let nodes: Vec<Node> = shapes
            .into_iter()
            .map(|shape| self.document.new_object(shape, style).into())
            .collect();
        let ids = nodes.iter().map(Node::id).collect();
        let placements = match &mut draw.replace {
            // 消した図形の親がまだあれば、その居場所へ並べる。
            Some(replace) if self.document.node(replace.parent).is_some() => {
                let inverse = replace.frame.inverse();
                let placements: Vec<Placement> = nodes
                    .into_iter()
                    .enumerate()
                    .map(|(offset, mut node)| {
                        if inverse != Affine::IDENTITY {
                            node.transform_by(inverse);
                        }
                        Placement {
                            parent: replace.parent,
                            index: replace.index + offset,
                            node,
                        }
                    })
                    .collect();
                replace.index += placements.len();
                placements
            }
            _ => self.document.append_placements(nodes),
        };
        self.history.push(
            EditCommand::new(CommandKind::Insert(placements)),
            &mut self.document,
        );
        ids
    }

    /// 既にあるパスの末尾に `points` (キャンバス座標。先頭は継ぎ足し先の末尾) の2点目以降を
    /// `steps` の種類で繋ぐ。パスでなくなっていたり消えていたりすれば何もしない。
    fn extend_path(&mut self, id: ObjectId, points: &[Point], steps: &[DrawKind]) {
        let Some(leaf) = self.document.leaf(id) else {
            return;
        };
        let mut object = leaf.object.clone();
        let Shape::Path(path) = &mut object.shape else {
            return;
        };
        let local: Vec<Point> = points.iter().map(|point| leaf.to_local(*point)).collect();
        append_segments(path, &local, steps, None);
        let before = vec![Node::Object(leaf.object.clone())];
        self.history.push(
            EditCommand::new(CommandKind::Replace {
                before,
                after: vec![Node::Object(object)],
            }),
            &mut self.document,
        );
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
            // 作ったものは1つの親 (今のレイヤーか、`c` で消した図形の親) に並んでいるので、
            // 親をまたぐことはない。
            let _ = self.group_objects(&made);
        }
        // `c` で消したきり何も描かず、消した図形の入っていたグループが空になったら、グループも
        // 消す (`d` で消したときと同じ姿にする)。
        if let Some(replace) = draw.replace {
            let is_layer = self
                .document
                .layers()
                .any(|layer| layer.id == replace.parent);
            if made.is_empty()
                && !is_layer
                && self.document.node(replace.parent).is_some()
                && self.document.child_count(replace.parent) == 0
            {
                self.delete_at(&[replace.parent]);
            }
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
            next.replace = draw.replace;
        }
    }
}
