//! 変形 (§4.1 の `m` `s` `r` `S` `R`)。掴んで、量を指定して、確定する。
//!
//! 確定するまでドキュメントには触らず、プレビューは [`Editor::visible_leaves`] が
//! 重ねて見せる。確定すると前後のスナップショットを差し替えとして履歴に積む (§9)。

use super::*;

/// 倍率の1押しぶん (§4.1)。1%。
const SCALE_STEP: f64 = 0.01;

/// 倍率を `delta` だけ動かす。ちょうど 0 には止めず、+1% と -1% のあいだを1押しで飛ぶ。
///
/// 倍率 0 では幅か高さが潰れ、矩形はパスへ降格し、そこから拡大し直しても元の形に
/// 戻らない。負の倍率 (鏡映) は受け付ける (§9)。
fn step_scale(current: f64, delta: f64) -> f64 {
    let next = current + delta;
    // 1% 刻みの足し引きで出る誤差を見込んで、0 の近くに着いたものも 0 とみなす。
    if next.abs() < SCALE_STEP / 2.0 || next.signum() != current.signum() {
        // 0 に着いた、または跨いだ。0 のぶん1押し余分に進める。
        next + SCALE_STEP * delta.signum()
    } else {
        next
    }
}

/// 変形の実行中だけ存在する状態 (§4.1 の `m` `s` `r` `S` `R`)。
///
/// 確定するまでドキュメントには触らない。変形後の姿はドキュメントの複製 `preview` に
/// 書き込み、描画は変形中だけそちらを見せる (オーバーレイ)。対象はオブジェクトでも
/// グループでもよい。
/// 確定すると、変形前と変形後のスナップショットを1つの差し替えとして履歴に積む。
#[derive(Debug, Clone)]
pub(super) struct PendingTransform {
    pub(super) verb: TransformVerb,
    /// 変形の基準点。小文字はカーソル、大文字は対象自身の中心 (§4.1)。
    pub(super) pivot: Point,
    /// 変形前の姿 (オブジェクトかグループ)。プレビューの作り直しと、履歴の「変える前」に
    /// 使う。親の座標系のまま持つ。
    pub(super) originals: Vec<Node>,
    /// `originals` のそれぞれについて、親の座標系からキャンバス座標への変換。
    /// 変形はキャンバス座標で指定するので、掛ける前にこれで内側の座標へ翻訳する。
    pub(super) worlds: Vec<Affine>,
    /// いまの量を掛けた姿を書き込んだ、ドキュメントの複製。描画だけに使う。
    pub(super) preview: Box<Document>,
    /// 開始時のカーソル。`m` はここから量だけ動いた位置へカーソルを運ぶ。
    pub(super) origin_cursor: Point,
    /// いまの量。
    pub(super) amount: TransformAmount,
}

impl PendingTransform {
    /// いま指定されている変形。
    fn affine(&self) -> Affine {
        let around = |inner: Affine| {
            Affine::translate(self.pivot.to_vec2())
                * inner
                * Affine::translate(-self.pivot.to_vec2())
        };
        let amount = self.amount;
        match self.verb {
            TransformVerb::Move => Affine::translate(amount.delta),
            TransformVerb::Scale | TransformVerb::ScaleAtCenter => {
                around(Affine::scale_non_uniform(amount.scale.x, amount.scale.y))
            }
            TransformVerb::Rotate | TransformVerb::RotateAtCenter => {
                around(Affine::rotate(amount.angle.to_radians()))
            }
        }
    }

    /// 変形前の姿に、いまの変形を掛けたもの。
    ///
    /// 変形はキャンバス座標で決まるので、グループの中のオブジェクトにはグループの内側の
    /// 座標へ翻訳して掛ける (`world⁻¹ · 変形 · world`)。グループの変換は剛体なので、画面上の
    /// 回転は内側でも回転、画面上の軸に沿った拡大は内側では回した軸に沿った拡大になる。
    ///
    /// グループは剛体の部分 (`m` `r`) を自分の変換に取り込み、拡大縮小 (`s`) は子の座標へ
    /// 焼き込む ([`Node::transform_by`])。
    fn transformed(&self) -> Vec<Node> {
        let affine = self.affine();
        self.originals
            .iter()
            .zip(&self.worlds)
            .map(|(source, &world)| {
                let mut node = source.clone();
                if world == Affine::IDENTITY {
                    node.transform_by(affine);
                } else {
                    node.transform_by(world.inverse() * affine * world);
                }
                node
            })
            .collect()
    }

    /// ステータスラインに出す、いまの変形量。
    fn label(&self) -> String {
        let amount = self.amount;
        match self.verb {
            TransformVerb::Move => format!("MOVE {:+}, {:+}", amount.delta.x, amount.delta.y),
            TransformVerb::Scale | TransformVerb::ScaleAtCenter => format!(
                "SCALE {}%, {}%",
                (amount.scale.x * 100.0).round(),
                (amount.scale.y * 100.0).round()
            ),
            TransformVerb::Rotate | TransformVerb::RotateAtCenter => {
                format!("ROTATE {:+}deg", amount.angle)
            }
        }
    }
}

impl Editor {
    /// 変形中なら、いまの量を示すラベル。ステータスラインに出す。
    pub fn transform_label(&self) -> Option<String> {
        self.transform().map(PendingTransform::label)
    }

    /// `m` `s` `r` `S` `R` — 暗黙の対象 (§3.2) を掴んで変形を始める。
    ///
    /// オペレータと違って目的語を待たないので、`s10+` のように押した直後から
    /// 量を指定できる (§4.1)。対象が無ければエラーにし、モードも選択もそのまま残す。
    pub(super) fn start_transform(&mut self, verb: TransformVerb) -> Result<(), Error> {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        // グループとその中身を一緒に選んでいたら、グループだけを動かす (二重に掛けない)。
        let targets = self.document.outermost(&targets);
        // 大文字は対象自身の中心、小文字はカーソルを基準点にする (§4.1)。中心は画面で見た
        // 外接矩形 (キャンバス座標) から取る。
        let pivot = if verb.pivots_at_center() {
            let bounds = targets
                .iter()
                .filter_map(|&id| self.document.bounding_box(id))
                .reduce(|a, b| a.union(b))
                .unwrap_or_default();
            Point::new((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0)
        } else {
            self.cursor
        };
        let originals: Vec<Node> = targets
            .iter()
            .filter_map(|&id| self.document.node(id).cloned())
            .collect();
        let worlds: Vec<Affine> = targets
            .iter()
            .filter_map(|&id| self.document.parent_world(id))
            .collect();
        self.consume_selection();
        self.state = ModeState::Transform(PendingTransform {
            verb,
            pivot,
            preview: Box::new(self.document.clone()),
            originals,
            worlds,
            origin_cursor: self.cursor,
            amount: TransformAmount::default(),
        });
        Ok(())
    }

    /// 暗黙の対象を量どおりに変形して、その場で確定する ([`Action::TransformBy`])。
    ///
    /// `.` による変形の繰り返しと `:move` `:scale` `:rotate` がここを通る。対話版と同じ
    /// 掴み方・基準点で始め、量を書き込んで確定する。
    pub(super) fn transform_by(
        &mut self,
        verb: TransformVerb,
        amount: TransformAmount,
    ) -> RunResult {
        self.start_transform(verb)?;
        if let Some(pending) = self.transform_mut() {
            pending.amount = amount;
        }
        // 対話版と同じく、`m` ならカーソルも一緒に運ぶ。
        self.refresh_transform_preview();
        self.confirm_transform();
        DONE
    }

    /// 変形中のモーション入力。量の指定になり、カーソルは (`m` を除いて) 動かない。
    pub(super) fn adjust_transform(&mut self, motion: Motion) {
        let grid = self.grid;
        let Some(pending) = self.transform_mut() else {
            return;
        };
        // 変形量は「1押し=1単位、カウントで倍数」。移動のカウントと同じ文法 (§5)。
        let (dx, dy, count) = match motion {
            Motion::Left(n) => (-1.0, 0.0, n),
            Motion::Right(n) => (1.0, 0.0, n),
            Motion::Up(n) => (0.0, -1.0, n),
            Motion::Down(n) => (0.0, 1.0, n),
            // 位置を飛ばすモーションは変形量にならない。
            _ => return,
        };
        let count = f64::from(count.max(1));
        let amount = &mut pending.amount;
        match pending.verb {
            TransformVerb::Move => amount.delta += Vec2::new(dx, dy) * count * grid,
            TransformVerb::Scale | TransformVerb::ScaleAtCenter => {
                // hjkl は軸別。1押し 1%。
                if dx != 0.0 {
                    amount.scale.x = step_scale(amount.scale.x, dx * count * SCALE_STEP);
                }
                if dy != 0.0 {
                    amount.scale.y = step_scale(amount.scale.y, dy * count * SCALE_STEP);
                }
            }
            // h/l で±。1押し 1度。上下は回転に使わない。
            TransformVerb::Rotate | TransformVerb::RotateAtCenter => amount.angle += dx * count,
        }
        self.refresh_transform_preview();
    }

    /// `+` / `-` — スケールを縦横まとめて増減する。
    pub(super) fn adjust_scale_uniform(&mut self, sign: f64, count: u32) {
        let Some(pending) = self.transform_mut() else {
            return;
        };
        if !matches!(
            pending.verb,
            TransformVerb::Scale | TransformVerb::ScaleAtCenter
        ) {
            return;
        }
        let step = sign * f64::from(count.max(1)) * SCALE_STEP;
        let scale = &mut pending.amount.scale;
        scale.x = step_scale(scale.x, step);
        scale.y = step_scale(scale.y, step);
        self.refresh_transform_preview();
    }

    /// プレビューを作り直す。変形前の姿に、いまの変換を掛け直す。
    ///
    /// ドキュメントには触らない。描画は [`Editor::visible_leaves`] から引く。
    pub(super) fn refresh_transform_preview(&mut self) {
        let Some(pending) = self.transform_mut() else {
            return;
        };
        for node in pending.transformed() {
            pending.preview.replace_node(&node);
        }
        // `m` は「掴んで運ぶ」ので、対象と一緒にカーソルも動く (§9)。
        if pending.verb == TransformVerb::Move {
            let to = pending.origin_cursor + pending.amount.delta;
            self.cursor = self.clamp_to_grid(to);
        }
    }

    /// `ESC` / `Enter` — 変形を確定して履歴に積む。
    ///
    /// 変形前と変形後のスナップショットをそのまま差し替えとして積む。undo は変形前の
    /// 姿を書き戻すだけなので、逆行列を使わずに必ず元へ戻る (§9)。
    pub(super) fn confirm_transform(&mut self) {
        let pending = match std::mem::replace(&mut self.state, ModeState::Normal) {
            ModeState::Transform(pending) => pending,
            other => {
                self.state = other;
                return;
            }
        };
        if pending.affine() == Affine::IDENTITY {
            return;
        }
        self.remember_edit(Action::TransformBy {
            verb: pending.verb,
            amount: pending.amount,
        });
        // プレビューは描画用なので使わず、いまの量から作り直す。`:move` のように
        // 量を直接書き込んで確定する経路はプレビューを通らない。
        let after = pending.transformed();
        self.history.push(
            EditCommand::new(CommandKind::Replace {
                before: pending.originals,
                after,
            }),
            &mut self.document,
        );
    }

    /// 描画する葉を z順に並べたもの。キャンバス座標への変換が付いてくる。
    ///
    /// 変形中は、ドキュメントではなくプレビューを書き込んだ複製から返す。ドキュメントは
    /// 確定するまで変形前のまま (§9)。
    pub fn visible_leaves(&self) -> Leaves<'_> {
        match self.transform() {
            Some(pending) => pending.preview.drawn_leaves(),
            None => self.document.drawn_leaves(),
        }
    }
}
