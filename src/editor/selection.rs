//! 対象の決め方 (§3.2) — カーソル直下、モーションの通過ルール、ビジュアルの選択集合。

use super::*;
use crate::document::Leaf;

/// 許容半径の画面上での下限 (論理px / §3.4)。
const HIT_MIN_SCREEN: f64 = 4.0;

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
            }
            VisualKind::Block => {
                // 矩形は動かすたびに引き直すので、選択も毎回作り直す。
                let cursor = path.last().copied().unwrap_or(self.cursor);
                let rect = Rect::from_points(anchor, cursor);
                self.document
                    .leaves()
                    .filter(|leaf| self.in_focus(leaf) && leaf.is_within(rect))
                    .map(|leaf| leaf.id())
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
        // ポップアップが開いているあいだは、閉じるまで選択を保つ (色選択の取り消しで
        // ビジュアルへ戻れるように)。
        if self.script_depth > 0 || self.popup.is_some() {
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
            .filter(|&id| self.document.contains(id) && self.id_in_focus(id))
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
    ///
    /// グリッドを細かくすると画面上で小さくなりすぎるので、画面の [`HIT_MIN_SCREEN`] を
    /// 下限にする (§9)。論理px で決めるので DPI は掛けない。
    pub fn hit_radius(&self) -> f64 {
        self.grid.max(HIT_MIN_SCREEN / self.view.zoom())
    }

    /// カーソル直下のオブジェクト (木の葉)。複数あればカーソルに近いほう、
    /// 同距離なら z順で上のものを採る。
    pub(super) fn object_under_cursor(&self) -> Option<ObjectId> {
        self.nearest_under_cursor(|_| true)
    }

    /// カーソル直下のうち、操作の対象に取れるもの。`:set focus` のあいだは今のレイヤーの
    /// 図形だけ (§4.4)。ほかのレイヤーの図形が手前にあっても、その奥の今のレイヤーの図形を採る。
    pub(super) fn target_under_cursor(&self) -> Option<ObjectId> {
        self.nearest_under_cursor(|leaf| self.in_focus(leaf))
    }

    /// 葉が操作の対象に取れるか。`:set focus` のあいだは今のレイヤーの葉だけ (§4.4)。
    pub(super) fn in_focus(&self, leaf: &Leaf) -> bool {
        !self.focus || leaf.layer() == Some(self.document.active_layer())
    }

    /// ID で指したものが操作の対象に取れるか。選択集合を絞るのに使う。
    fn id_in_focus(&self, id: ObjectId) -> bool {
        !self.focus || self.document.layer_of(id) == Some(self.document.active_layer())
    }

    fn nearest_under_cursor(&self, accept: impl Fn(&Leaf) -> bool) -> Option<ObjectId> {
        let radius = self.hit_radius();
        let mut best: Option<(ObjectId, f64)> = None;
        for leaf in self.document.leaves().filter(|leaf| accept(leaf)) {
            // 図形ではなくカーソルのほうをオブジェクトの座標系へ移して測る (§9)。グループの
            // 変換は剛体なので、許容半径も外接矩形による粗い判定もそのまま使える。
            let cursor = leaf.to_local(self.cursor);
            // まず外接矩形で粗く判定し、通ったものだけ正確に測る。輪郭までの距離は
            // 図形をパスへ均してから測るので、遠くのオブジェクトまで律儀に計算すると
            // 打鍵ごとに効いてくる。
            if !bounds_near(leaf.object.bounding_box(), point_bounds(cursor), radius) {
                continue;
            }
            let distance = leaf.object.distance_to(cursor);
            if distance > radius {
                continue;
            }
            // `<=` にしてあるので、同距離なら後ろ (z順で上) が勝つ。
            if best.is_none_or(|(_, best_distance)| distance <= best_distance) {
                best = Some((leaf.id(), distance));
            }
        }
        best.map(|(id, _)| id)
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
        // 制御点の編集 (§4.7) では hjkl を格子へ寄せず、掴んだ点をちょうど格子1つぶんずつ動かす。
        // 制御点はふつう格子の上に無いので、寄せると最初の1押しで斜めに跳ぶ。
        let step_to = |point: Point| {
            if self.mode() == Mode::Points {
                vec![self.clamp_to_canvas(point)]
            } else {
                single(point)
            }
        };
        match motion {
            Motion::Left(n) => step_to(Point::new(from.x - step(n), from.y)),
            Motion::Right(n) => step_to(Point::new(from.x + step(n), from.y)),
            Motion::Up(n) => step_to(Point::new(from.x, from.y - step(n))),
            Motion::Down(n) => step_to(Point::new(from.x, from.y + step(n))),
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
                    // 辿るのは葉だけ (§9)。カーソルがどれにも乗っていなければ、`w` は先頭から、
                    // `b` は末尾から数える。端まで来たらそこで止まる。
                    let step = if forward {
                        self.document.next_leaf(at)
                    } else {
                        self.document.prev_leaf(at)
                    };
                    let Some(leaf) = step else {
                        break;
                    };
                    points.push(self.clamp_to_canvas(leaf.anchor()));
                    at = Some(leaf.id());
                }
                points
            }
            Motion::EndOfObject(count) => {
                // vim の `e` と同じく、乗っているオブジェクトの末尾にまだいなければそこへ、
                // もう末尾にいれば次のオブジェクトの末尾へ (§9)。カウントぶん繰り返す。
                // どれにも乗っていなければ `w` と同じく先頭から数える。
                let mut points = Vec::new();
                let mut at = self.object_under_cursor();
                let mut position = from;
                for _ in 0..count.max(1) {
                    let current = at.and_then(|id| self.document.leaf(id)).filter(|leaf| {
                        (self.clamp_to_canvas(leaf.end_point()) - position).hypot() > 1e-9
                    });
                    let Some(leaf) = current.or_else(|| self.document.next_leaf(at)) else {
                        break;
                    };
                    position = self.clamp_to_canvas(leaf.end_point());
                    points.push(position);
                    at = Some(leaf.id());
                }
                points
            }
        }
    }

    /// 線分が掠めたオブジェクト (§4.1 の通過ルール)。
    pub(super) fn objects_along(&self, from: Point, to: Point) -> Vec<ObjectId> {
        let radius = self.hit_radius();
        self.document
            .leaves()
            .filter(|leaf| self.in_focus(leaf))
            .filter(|leaf| {
                // カーソルの線分をオブジェクトの座標系へ移して測る (§9)。
                let line = Line::new(leaf.to_local(from), leaf.to_local(to));
                bounds_near(
                    leaf.object.bounding_box(),
                    Rect::from_points(line.p0, line.p1),
                    radius,
                ) && leaf.object.distance_to_line(line) <= radius
            })
            .map(|leaf| leaf.id())
            .collect()
    }

    /// オペレータがモーションで指す対象 (§4.1 の通過ルール)。
    ///
    /// カーソルが辿る経路を線分の列とみなし、掠めたオブジェクトすべてを対象にする。
    /// `v` + 同じモーション + オペレータ と同じ結果になる。
    pub(super) fn motion_targets(&self, motion: Motion) -> Vec<ObjectId> {
        let mut found = Vec::new();
        let mut from = self.cursor;
        for to in self.motion_path(motion) {
            for id in self.objects_along(from, to) {
                if !found.contains(&id) {
                    found.push(id);
                }
            }
            from = to;
        }
        found
    }

    /// オペレータの目的語を返す。見つからなければエラーの文言。
    ///
    /// 結果は z順に整えて返す。ヤンクした並びがそのままレジスタの並びになるため。
    pub(super) fn resolve_target(&self, target: Target) -> Result<Vec<ObjectId>, Error> {
        match target {
            Target::Motion(motion) => {
                let targets = self.motion_targets(motion);
                if targets.is_empty() {
                    return Err("no object along the motion".into());
                }
                Ok(self.document.in_z_order(&targets))
            }
            Target::Implicit => self.resolve(TargetPolicy::Implicit),
            Target::Group(levels) => Ok(vec![self.group_at_cursor(levels)?]),
            Target::Layer => Ok(self.layer_targets_at_cursor()?),
            // ヒントの目的語はラベルで選ばれた1つに決まるので、ここでは解決しない。
            Target::Hint => unreachable!("ヒントの目的語はラベルで決まる"),
        }
    }

    /// `al` が指す葉 — カーソル直下の葉が属するレイヤーの葉すべて (§4.1)。z順。
    ///
    /// レイヤーの箱は指さない。箱の操作 (削除・名前・表示・ロック) は `:` コマンドに
    /// 揃っている。隠したレイヤーとロックしたレイヤーは [`Document::leaves`] が飛ばす
    /// ので、カーソル直下に見つかることもなければ、指されることもない。
    pub(super) fn layer_targets_at_cursor(&self) -> Result<Vec<ObjectId>, Error> {
        let under = self
            .target_under_cursor()
            .ok_or("no object under the cursor")?;
        let layer = self
            .document
            .layer_of(under)
            .ok_or("no object under the cursor")?;
        Ok(self
            .document
            .leaves()
            .filter(|leaf| leaf.layer() == Some(layer))
            .map(|leaf| leaf.id())
            .collect())
    }

    /// `ag` が指すグループ (§4.1)。カーソル直下の葉を含むグループの、内側から `levels` 段目。
    /// 外側に足りなければいちばん外側 (レイヤーの直下) で止まる。
    pub(super) fn group_at_cursor(&self, levels: u32) -> Result<ObjectId, Error> {
        let groups = self.groups_at_cursor()?;
        let index = usize::try_from(levels.max(1) - 1).unwrap_or(usize::MAX);
        Ok(groups[index.min(groups.len() - 1)])
    }

    /// 今のレイヤーの名前。レイヤーが2枚以上あるときと、今のレイヤーを隠しているかロック
    /// しているときだけ。後者は印 (`(locked)` など) を付ける。ステータスラインに出す (§6)。
    pub fn layer_label(&self) -> Option<String> {
        let active = self.document.active_layer();
        let (index, layer) = self
            .document
            .layers()
            .enumerate()
            .find(|(_, layer)| layer.id == active)?;
        let state = self.document.layer_state(active)?;
        let marks = super::ex::layer_marks(&state);
        if marks.is_empty() && self.document.layers().nth(1).is_none() {
            return None;
        }
        let name = layer
            .name
            .clone()
            .unwrap_or_else(|| format!("layer{index}"));
        Some(format!("{name}{marks}"))
    }

    /// カーソル直下のオブジェクトを囲むグループの段数 (レイヤーは数えない)。ステータスラインに
    /// 出す (§6)。何も無いか、グループに入っていなければ 0。
    pub fn group_depth_at_cursor(&self) -> usize {
        self.object_under_cursor()
            .map_or(0, |leaf| self.document.enclosing_groups(leaf).len())
    }

    /// カーソル直下の葉を囲むグループを、内側から外側へ。レイヤーは含めない。
    fn groups_at_cursor(&self) -> Result<Vec<ObjectId>, Error> {
        let leaf = self
            .target_under_cursor()
            .ok_or("no object under the cursor")?;
        let groups = self.document.enclosing_groups(leaf);
        if groups.is_empty() {
            return Err("not in a group".into());
        }
        Ok(groups)
    }

    /// ビジュアルの `ag` — カーソル直下の葉を含むいちばん内側のグループを選ぶ。それを
    /// (またはその外側を) もう選んでいれば、`levels` 段だけ外側へ広げる (§4.3)。
    ///
    /// vim の `vap` を重ねるのと同じ感覚。選んだグループの中にあったものは選択から外す
    /// (グループに付いてくる)。いちばん外側まで広げたあとはエラーにして何も変えない。
    pub(super) fn select_group(&mut self, levels: u32) -> RunResult {
        let groups = self.groups_at_cursor()?;
        let levels = usize::try_from(levels.max(1)).unwrap_or(usize::MAX);
        let selection = self.selection().to_vec();
        let current = groups.iter().rposition(|id| selection.contains(id));
        let index = match current {
            Some(at) if at + 1 >= groups.len() => return Err("no outer group".into()),
            Some(at) => (at + levels).min(groups.len() - 1),
            None => (levels - 1).min(groups.len() - 1),
        };
        let chosen = groups[index];
        let inside: Vec<bool> = selection
            .iter()
            .map(|&id| id == chosen || self.document.enclosing_groups(id).contains(&chosen))
            .collect();
        let Some(visual) = self.visual_mut() else {
            return DONE;
        };
        let mut kept = inside.iter();
        visual
            .selection
            .retain(|_| !kept.next().copied().unwrap_or(false));
        visual.selection.push(chosen);
        DONE
    }

    /// ビジュアルの `al` — カーソル直下の葉が属するレイヤーの葉すべてを選ぶ (§4.3)。
    /// すでに選んでいても置き換える。カーソル直下に何も無ければエラーで、選択はそのまま。
    pub(super) fn select_layer(&mut self) -> RunResult {
        let leaves = self.layer_targets_at_cursor()?;
        let Some(visual) = self.visual_mut() else {
            return DONE;
        };
        visual.selection = leaves;
        DONE
    }

    /// ビジュアルの `"<reg>` — 今の選択集合を名前つきの枠へ覚えてノーマルへ戻る (§4.3)。
    ///
    /// 選択が空ならエラーにしてビジュアルのまま残す。覚えたあとも通常の操作と同じく
    /// `gv` で戻せるように控える (`last_selection` とは別の枠)。
    pub(super) fn store_selection(&mut self, register: char) -> RunResult {
        let selection = self.selection().to_vec();
        if selection.is_empty() {
            return Err("nothing selected".into());
        }
        self.named_selections.insert(register, selection);
        self.consume_selection();
        info(format!("stored selection \"{register}\""))
    }

    /// ノーマルの `"<reg>v` — 名前つきの枠に覚えた選択を復元してビジュアルへ入る (§4.1)。
    ///
    /// `gv` と同じく、消えたオブジェクトと `:set focus` のあいだに今のレイヤーの外にある
    /// ものは落とす。枠が無い、または覚えたものがすべて消えていればエラー。
    pub(super) fn restore_named_selection(&mut self, register: char) -> RunResult {
        let Some(stored) = self.named_selections.get(&register) else {
            return Err(format!("no selection in \"{register}\"").into());
        };
        let restored: Vec<ObjectId> = stored
            .iter()
            .copied()
            .filter(|&id| self.document.contains(id) && self.id_in_focus(id))
            .collect();
        if restored.is_empty() {
            return Err(format!("selection \"{register}\" is gone").into());
        }
        self.state = ModeState::Visual(VisualState {
            kind: VisualKind::Touch,
            selection: restored,
            anchor: self.cursor,
            trail: vec![self.cursor],
        });
        DONE
    }

    /// 操作が宣言した決め方で対象を求める (§3.2)。見つからなければエラー。
    ///
    /// エラーのときは何も変えていないので、呼び出し側は `?` でそのまま返せばよい。
    pub(super) fn resolve(&self, policy: TargetPolicy) -> Result<Vec<ObjectId>, Error> {
        let selection = match (policy, self.visual()) {
            (TargetPolicy::Implicit, Some(visual)) => Some(&visual.selection),
            _ => None,
        };
        let targets: Vec<ObjectId> = match selection {
            // 選択が空でもカーソル直下には落ちない。`<C-v>` で何も囲まずに `d` を
            // 押して、カーソル直下が消えてしまわないように (§9)。消えたものは落とす。
            // `:set focus` のあいだは今のレイヤーの外を落とす。選んだあとにレイヤーを切り替えても、
            // ほかのレイヤーの図形には効かない。
            Some(selection) => {
                let mut ids = self.document.in_z_order(selection);
                ids.retain(|&id| self.id_in_focus(id));
                ids
            }
            None => self.target_under_cursor().into_iter().collect(),
        };
        if targets.is_empty() {
            return Err(match selection {
                Some(_) => "nothing selected",
                None => "no object under the cursor",
            }
            .into());
        }
        Ok(targets)
    }
}
