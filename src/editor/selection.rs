//! 対象の決め方 (§3.2) — カーソル直下、モーションの通過ルール、ビジュアルの選択集合。

use super::*;

/// 操作が対象をどう決めるか (§3.2)。対象を取る操作はどれもこのどちらかを宣言する。
///
/// どちらも、対象が無ければエラーにして何も変えない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TargetPolicy {
    /// 暗黙の対象。ビジュアル (とそこから入ったコマンドライン) では選択集合、
    /// それ以外ではカーソル直下。選択が空でもカーソル直下には落ちない。
    Implicit,
    /// カーソル直下だけ。`x`。
    UnderCursor,
}

/// ビジュアルモードの2種類 (§4.3)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualKind {
    /// `v` — 通過したオブジェクトを積み上げていく。
    Touch,
    /// `<C-v>` — アンカーとカーソルの矩形に完全に含まれるものを選ぶ。
    Block,
}

/// ビジュアルモード中だけ存在する状態 (§4.3)。
#[derive(Debug, Clone)]
pub(super) struct VisualState {
    pub(super) kind: VisualKind,
    /// 選択集合 (§3.2)。ビジュアルの中にしか無い。ノーマルへ戻ると消費される。
    pub(super) selection: Vec<ObjectId>,
    /// `<C-v>` の矩形の基準。`v` では使わない。
    pub(super) anchor: Point,
    /// `v` に入ってからのカーソルの軌跡。通過ルールの「見えない線」を可視化する (§6)。
    /// `<C-v>` は矩形そのものが見えるので使わない。
    pub(super) trail: Vec<Point>,
}

/// 2つの外接矩形が `margin` 以内に近づいているか。輪郭までの距離を測る前の粗い判定。
///
/// 図形は自分の外接矩形の内側にあるので、矩形どうしが `margin` より離れていれば、
/// 中身どうしも必ず `margin` より離れている。逆は言えないので、ここを通ったものだけ
/// 正確に測り直す。
pub(super) fn bounds_near(a: Rect, b: Rect, margin: f64) -> bool {
    a.x0 <= b.x1 + margin && b.x0 <= a.x1 + margin && a.y0 <= b.y1 + margin && b.y0 <= a.y1 + margin
}

/// 点を面積 0 の矩形として扱う。[`bounds_near`] に渡すため。
pub(super) fn point_bounds(point: Point) -> Rect {
    Rect::new(point.x, point.y, point.x, point.y)
}

impl Editor {
    /// 選択中のオブジェクトの ID。描画とステータス表示に使う。
    ///
    /// 選択集合はビジュアルの中にしか無いので、それ以外では空。
    pub fn selection(&self) -> &[ObjectId] {
        self.visual().map_or(&[], |visual| &visual.selection)
    }

    /// `<C-v>` の選択矩形。描画に使う。
    pub fn visual_rect(&self) -> Option<Rect> {
        let visual = self.visual()?;
        (visual.kind == VisualKind::Block).then(|| Rect::from_points(visual.anchor, self.cursor))
    }

    /// `v` で通ってきた軌跡。描画に使う (§6)。
    pub fn visual_trail(&self) -> &[Point] {
        match self.visual() {
            Some(visual) if visual.kind == VisualKind::Touch => &visual.trail,
            _ => &[],
        }
    }

    /// `v` / `<C-v>` — ビジュアルモードに入る。
    pub(super) fn start_visual(&mut self, kind: VisualKind) {
        self.state = ModeState::Visual(VisualState {
            kind,
            selection: Vec::new(),
            anchor: self.cursor,
            trail: vec![self.cursor],
        });
        if kind == VisualKind::Touch {
            // 押した時点でカーソル直下にあるものは選択に入る (§4.3)。
            self.extend_selection_along(&[self.cursor]);
        }
    }

    /// 経路が掠めたオブジェクトを選択に加える。`<C-v>` では矩形から選び直す。
    pub(super) fn extend_selection_along(&mut self, path: &[Point]) {
        let Some(visual) = self.visual_mut() else {
            return;
        };
        let (kind, anchor) = (visual.kind, visual.anchor);
        let found: Vec<ObjectId> = match kind {
            VisualKind::Touch => {
                let mut from = self.cursor;
                let mut found = Vec::new();
                for &to in path {
                    found.extend(self.objects_along(from, to));
                    from = to;
                }
                found
                    .into_iter()
                    .filter_map(|z| self.document.object_at_z(z).map(|object| object.id))
                    .collect()
            }
            VisualKind::Block => {
                // 矩形は動かすたびに引き直すので、選択も毎回作り直す。
                let cursor = path.last().copied().unwrap_or(self.cursor);
                let rect = Rect::from_points(anchor, cursor);
                self.document
                    .objects_in_z_order()
                    .filter(|object| object.is_within(rect))
                    .map(|object| object.id)
                    .collect()
            }
        };
        let Some(visual) = self.visual_mut() else {
            return;
        };
        match kind {
            VisualKind::Touch => {
                // 動かなかった打鍵で同じ点を重ねない。
                for &point in path {
                    if visual.trail.last() != Some(&point) {
                        visual.trail.push(point);
                    }
                }
                for id in found {
                    if !visual.selection.contains(&id) {
                        visual.selection.push(id);
                    }
                }
            }
            VisualKind::Block => visual.selection = found,
        }
    }

    /// ビジュアル (とそこから入ったコマンドライン) を終えてノーマルへ戻り、選択を消費する。
    ///
    /// 消費した選択は `gv` で戻せるように控える (§4.3)。ノーマルから入ったコマンド
    /// ラインもここでノーマルへ戻る。作図中と変形中には何もしない。
    ///
    /// スクリプト (M10) の実行中は何もしない。ユーザーコマンドが `vink.ex` で `:fill` と
    /// `:stroke` を続けて呼ぶと、1つめが選択を消費して2つめがカーソル直下に効いてしまう。
    /// 最も外側の呼び出しが終わったところで消費する。
    pub(super) fn consume_selection(&mut self) {
        if self.script_depth > 0 {
            return;
        }
        let selection = match std::mem::replace(&mut self.state, ModeState::Normal) {
            ModeState::Visual(visual)
            | ModeState::Command {
                return_to: CommandReturn::Visual(visual),
            } => visual.selection,
            ModeState::Normal
            | ModeState::Command {
                return_to: CommandReturn::Normal,
            } => return,
            other => {
                self.state = other;
                return;
            }
        };
        if !selection.is_empty() {
            self.last_selection = selection;
        }
    }

    /// `gv` — 直前の選択を復元してビジュアルモードへ戻る (§4.3)。
    pub(super) fn restore_selection(&mut self) -> RunResult {
        // ドキュメントから消えたオブジェクトは復元しない。
        let restored: Vec<ObjectId> = self
            .last_selection
            .iter()
            .copied()
            .filter(|&id| self.document.object_by_id(id).is_some())
            .collect();
        if restored.is_empty() {
            return Err("no previous selection".into());
        }
        // 選択を積み上げる側の状態で戻す。矩形選択はアンカーが失われているため。
        self.state = ModeState::Visual(VisualState {
            kind: VisualKind::Touch,
            selection: restored,
            anchor: self.cursor,
            trail: vec![self.cursor],
        });
        DONE
    }

    /// カーソル直下と判定する許容半径。現在のグリッド幅1つぶん (§9)。
    ///
    /// カーソルは常にグリッド交点にあるので、隣の交点まで届かない範囲に限っている。
    /// これより広くすると、隣の交点に乗っているつもりの線まで拾ってしまう。
    ///
    /// 既定値の固定ではなく現在の幅に追従させるのは、`w` の着地点が代表点をグリッドへ
    /// 丸めた位置であり、その丸めのずれが最大で交点間隔の半対角になるため。固定にすると
    /// `:set` でグリッドを広げたとたん、着地した先で対象を掴めなくなる。
    pub fn hit_radius(&self) -> f64 {
        self.grid
    }

    /// カーソル直下のオブジェクト。複数あればカーソルに近いほう、
    /// 同距離なら z順で上のものを採る。
    pub(super) fn object_under_cursor(&self) -> Option<ZIndex> {
        let radius = self.hit_radius();
        let mut best: Option<(ZIndex, f64)> = None;
        for (z, object) in self.document.objects_in_z_order().enumerate() {
            // まず外接矩形で粗く判定し、通ったものだけ正確に測る。輪郭までの距離は
            // 図形をパスへ均してから測るので、遠くのオブジェクトまで律儀に計算すると
            // 打鍵ごとに効いてくる。
            if !bounds_near(object.bounding_box(), point_bounds(self.cursor), radius) {
                continue;
            }
            let distance = object.distance_to(self.cursor);
            if distance > radius {
                continue;
            }
            // `<=` にしてあるので、同距離なら後ろ (z順で上) が勝つ。
            if best.is_none_or(|(_, best_distance)| distance <= best_distance) {
                best = Some((z, distance));
            }
        }
        best.map(|(z, _)| z)
    }

    /// `w` / `b` を1つぶん進めた先。`from` は起点となるオブジェクト (無ければ `None`)。
    pub(super) fn step_object(&self, from: Option<ZIndex>, forward: bool) -> Option<ZIndex> {
        let len = self.document.object_count();
        if len == 0 {
            return None;
        }
        let next = if forward {
            from.map_or(0, |z| z + 1).min(len - 1)
        } else {
            from.unwrap_or(len).saturating_sub(1)
        };
        (Some(next) != from).then_some(next)
    }

    /// モーションが辿る経路。カーソルからの中継点を順に並べる。
    ///
    /// 位置モーションは行き先1点だけ。`w` / `b` はカウントぶん1つずつ辿るので、
    /// 中間のオブジェクトも経路に載る。通過ルール (§4.1) はこの経路を線分の列とみなす。
    pub(super) fn motion_path(&self, motion: Motion) -> Vec<Point> {
        let step = |count: u32| f64::from(count) * self.grid;
        let canvas = self.document.canvas;
        let from = self.cursor;
        let single = |point: Point| vec![self.clamp_to_grid(point)];
        match motion {
            Motion::Left(n) => single(Point::new(from.x - step(n), from.y)),
            Motion::Right(n) => single(Point::new(from.x + step(n), from.y)),
            Motion::Up(n) => single(Point::new(from.x, from.y - step(n))),
            Motion::Down(n) => single(Point::new(from.x, from.y + step(n))),
            // 縦の端は x を、横の端は y を保つ。4つで軸対称の組になる。
            // キャンバスの角へは `gg0` / `G$` のように2つ重ねて届く。
            Motion::ColumnStart => single(Point::new(from.x, 0.0)),
            Motion::ColumnEnd => single(Point::new(from.x, canvas.height)),
            Motion::LineStart => single(Point::new(0.0, from.y)),
            Motion::LineEnd => single(Point::new(canvas.width, from.y)),
            // グリッドの N 行目 / N 列目 (§4.1)。0 始まりなので `{N}G` は `gg{N}j` と同じ所。
            // キャンバスの外を指したら端の交点で止まる。
            Motion::Row(n) => single(Point::new(from.x, step(n))),
            Motion::Column(n) => single(Point::new(step(n), from.y)),
            // 画面に対する移動 (§4.1)。キャンバスではなく見えている範囲で決まるので、
            // ズームしていなければ `gg` / `G` と同じ所に着く。
            Motion::ScreenTop => single(Point::new(from.x, self.view.visible().y0)),
            Motion::ScreenMiddleRow => single(Point::new(from.x, self.view.visible().center().y)),
            Motion::ScreenBottom => single(Point::new(from.x, self.view.visible().y1)),
            Motion::ScreenLeft => single(Point::new(self.view.visible().x0, from.y)),
            Motion::ScreenMiddleColumn => {
                single(Point::new(self.view.visible().center().x, from.y))
            }
            Motion::ScreenRight => single(Point::new(self.view.visible().x1, from.y)),
            Motion::NextObject(count) | Motion::PrevObject(count) => {
                let forward = matches!(motion, Motion::NextObject(_));
                let mut points = Vec::new();
                let mut at = self.object_under_cursor();
                for _ in 0..count.max(1) {
                    let Some(z) = self.step_object(at, forward) else {
                        break;
                    };
                    let Some(object) = self.document.object_at_z(z) else {
                        break;
                    };
                    points.push(self.clamp_to_canvas(object.anchor()));
                    at = Some(z);
                }
                points
            }
        }
    }

    /// 線分が掠めたオブジェクト (§4.1 の通過ルール)。
    pub(super) fn objects_along(&self, from: Point, to: Point) -> Vec<ZIndex> {
        let line = Line::new(from, to);
        let radius = self.hit_radius();
        let span = Rect::from_points(from, to);
        self.document
            .objects_in_z_order()
            .enumerate()
            .filter(|(_, object)| {
                bounds_near(object.bounding_box(), span, radius)
                    && object.distance_to_line(line) <= radius
            })
            .map(|(z, _)| z)
            .collect()
    }

    /// オペレータがモーションで指す対象 (§4.1 の通過ルール)。
    ///
    /// カーソルが辿る経路を線分の列とみなし、掠めたオブジェクトすべてを対象にする。
    /// `v` + 同じモーション + オペレータ と同じ結果になる。
    pub(super) fn motion_targets(&self, motion: Motion) -> Vec<ZIndex> {
        let mut found = Vec::new();
        let mut from = self.cursor;
        for to in self.motion_path(motion) {
            for z in self.objects_along(from, to) {
                if !found.contains(&z) {
                    found.push(z);
                }
            }
            from = to;
        }
        found
    }

    /// オペレータの目的語を z順の位置で返す。見つからなければエラーの文言。
    ///
    /// 結果は z順に整えて返す。ヤンクした並びがそのままレジスタの並びになるため。
    pub(super) fn resolve_target(&self, target: Target) -> Result<Vec<ZIndex>, Error> {
        match target {
            Target::Motion(motion) => {
                let mut targets = self.motion_targets(motion);
                if targets.is_empty() {
                    return Err("no object along the motion".into());
                }
                targets.sort_unstable();
                targets.dedup();
                Ok(targets)
            }
            Target::Implicit => self.resolve(TargetPolicy::Implicit),
        }
    }

    /// 操作が宣言した決め方で対象を求める (§3.2)。見つからなければエラー。
    ///
    /// エラーのときは何も変えていないので、呼び出し側は `?` でそのまま返せばよい。
    pub(super) fn resolve(&self, policy: TargetPolicy) -> Result<Vec<ZIndex>, Error> {
        let selection = match (policy, self.visual()) {
            (TargetPolicy::Implicit, Some(visual)) => Some(&visual.selection),
            _ => None,
        };
        let mut targets: Vec<ZIndex> = match selection {
            // 選択が空でもカーソル直下には落ちない。`<C-v>` で何も囲まずに `d` を
            // 押して、カーソル直下が消えてしまわないように (§9)。
            Some(selection) => selection
                .iter()
                .filter_map(|&id| self.document.z_of(id))
                .collect(),
            None => self.object_under_cursor().into_iter().collect(),
        };
        if targets.is_empty() {
            return Err(match selection {
                Some(_) => "nothing selected",
                None => "no object under the cursor",
            }
            .into());
        }
        targets.sort_unstable();
        targets.dedup();
        Ok(targets)
    }
}
