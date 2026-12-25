//! ヒントジャンプ (§4.1 の `f` `F`)。ラベルの振り方と入力は [`crate::hint`]。

use super::*;
use crate::hint::{HintOutcome, HintTarget};

impl Editor {
    /// 表示中のヒント。描画に使う。
    pub fn hints(&self) -> Option<&HintState> {
        match &self.pending {
            Some(PendingInput::Hint { state, .. }) => Some(state),
            _ => None,
        }
    }

    /// `f` — オブジェクトへのヒントジャンプ。
    ///
    /// グリッド交点は対象にしない。規則的に並んでいるので、相対目盛りを見て
    /// `15j` のように数えて動けば足りる (§9)。
    ///
    /// `operator` があれば、その目的語としての `f` — ラベルで選んだ1つに実行する (§4.1)。
    /// ラベルを振るのは操作の対象に取れる葉だけで、`:set focus` のあいだは今のレイヤーの
    /// 図形だけになる。途中の図形は巻き込まない (§9)。
    pub(super) fn start_hint(&mut self, operator: Option<Operator>) -> RunResult {
        let objects: Vec<(Point, HintTarget)> = self
            .document
            .leaves()
            .filter(|leaf| operator.is_none() || self.in_focus(leaf))
            .map(|leaf| (leaf.anchor(), HintTarget::Object(leaf.id())))
            .collect();
        self.show_hints(objects, operator, "no objects to jump to")
    }

    /// 候補にラベルを振り、その入力を待つ。候補が無ければ `none` のエラー。
    pub(super) fn show_hints(
        &mut self,
        candidates: Vec<(Point, HintTarget)>,
        operator: Option<Operator>,
        none: &str,
    ) -> RunResult {
        if candidates.is_empty() {
            return Err(none.into());
        }
        self.pending = Some(PendingInput::Hint {
            state: HintState::labeled(candidates),
            operator,
        });
        DONE
    }

    /// `F` — カーソル直下のオブジェクトの注目点へのヒントジャンプ (§4.1)。
    ///
    /// 小文字の `f` がオブジェクトのあいだを飛ぶのに対し、オブジェクトの中を飛ぶ。
    /// 図形どうしを角や端点や中心で繋ぐための道具で、ドローモードでも効く。
    /// 注目点の種類は図形ごとに決まる ([`Object::snap_points`])。
    pub(super) fn start_point_hint(&mut self) -> RunResult {
        let id = self.resolve(TargetPolicy::UnderCursor)?[0];
        let points: Vec<(Point, HintTarget)> = self
            .document
            .leaf(id)
            .map(|leaf| leaf.snap_points())
            .unwrap_or_default()
            .into_iter()
            .map(|point| (point, HintTarget::Point(point)))
            .collect();
        self.show_hints(points, None, "no points to jump to")?;
        // ラベルはカーソルの所の図形に付く。画面が離れていたら戻す (§6)。
        self.follow_cursor();
        DONE
    }

    /// ヒント表示中の打鍵。ラベルの入力として扱う。
    ///
    /// 呼ばれた時点でヒントは入力待ちから外してある。続きを待つときだけ戻す。
    pub(super) fn feed_hint(
        &mut self,
        mut state: HintState,
        operator: Option<Operator>,
        key: Key,
    ) -> RunResult {
        // ESC でヒントを取り消す。ラベルにならない打鍵も同じ。
        if key.code == KeyCode::Esc && !key.ctrl {
            return DONE;
        }
        let Some(c) = key.label_char() else {
            return DONE;
        };
        match state.feed(c) {
            HintOutcome::Pending => {
                self.pending = Some(PendingInput::Hint { state, operator });
            }
            HintOutcome::NoMatch => return Err("no such hint".into()),
            HintOutcome::Chosen(target) => match operator {
                // オペレータの目的語は選んだ1つだけ。カーソルは動かさず、`.` には
                // カーソル直下への操作として覚える (§4.1、§9)。
                Some(operator) => {
                    let HintTarget::Object(id) = target else {
                        unreachable!("オペレータのヒントはオブジェクトだけを指す");
                    };
                    return self.apply_operator_to(operator, &[id], 1, Target::Implicit);
                }
                None => self.take_hint(target),
            },
        }
        DONE
    }

    /// 選ばれたものへ移る。
    ///
    /// `f` で選んだオブジェクトは、ビジュアルモードでは選択への個別追加になる (§4.3)。
    /// `F` で選んだ点へはどのモードでも飛ぶ。ビジュアルでは動いた経路が普通の
    /// モーションと同じく選択に効く。
    fn take_hint(&mut self, target: HintTarget) {
        let to = match target {
            HintTarget::Object(id) => {
                if let Some(visual) = self.visual_mut() {
                    if !visual.selection.contains(&id) {
                        visual.selection.push(id);
                    }
                    return;
                }
                let Some(anchor) = self.document.leaf(id).map(|leaf| leaf.anchor()) else {
                    return;
                };
                anchor
            }
            HintTarget::Point(point) => point,
            HintTarget::PathPoint(index) => {
                self.grab_point(index);
                return;
            }
        };
        // 跳躍の着地は丸めない (§3.2)。格子から外れた角や中点にもぴったり載る。
        let to = self.clamp_to_canvas(to);
        if self.mode() == Mode::Visual {
            self.extend_selection_along(&[to]);
        }
        // ヒントは画面の端から端まで飛ぶので、モーション以上に戻りたくなる (§4.1)。
        if to != self.cursor {
            self.jumps.record(self.cursor);
        }
        self.cursor = to;
    }
}
