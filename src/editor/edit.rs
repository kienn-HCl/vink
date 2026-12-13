//! ドキュメントを変える編集とレジスタ — オペレータ、ペースト、`.`、マクロ、undo (§4.1)。

use super::*;

/// ヤンクしたオブジェクトの控え。
///
/// 位置は絶対座標のまま、z順に並べて保持する。`origin` はヤンクしたときのカーソルで、
/// `p` の持ち手になる。絶対座標のまま持つので、どの持ち手で貼っても
/// 複数オブジェクトの相対配置は保たれる (§4.1)。
#[derive(Debug, Clone)]
pub(super) struct Register {
    pub(super) objects: Vec<Object>,
    pub(super) origin: Point,
}

/// マクロの状態 (§4.1)。
///
/// ドットリピートが「編集コマンドの繰り返し」なのに対し、マクロは打鍵そのものを
/// 記録して流し直す。移動もモード遷移も含めて再現できる。
#[derive(Debug, Clone, Default)]
pub(super) struct Macros {
    /// 録画中のレジスタ名。
    pub(super) recording: Option<char>,
    /// 録画中に溜めている打鍵。
    pub(super) buffer: Vec<Key>,
    pub(super) registers: HashMap<char, Vec<Key>>,
    /// 再生の入れ子の深さ。マクロが自分自身を呼ぶ形を止めるために数える。
    pub(super) depth: u32,
}

/// マクロ再生の入れ子をここまでに制限する。
/// 自己再帰を書けてしまうため、際限なく潜らせない。
pub(super) const MACRO_MAX_DEPTH: u32 = 32;

/// ビジュアルで `.` を押したとき、直前の編集を選択集合へ向け直す (§4.3)。
///
/// 目的語は暗黙の対象 ([`TargetPolicy::Implicit`] の流れ) に置き換える。`dw` を繰り返しても
/// 線分が掠めるものではなく選択集合が消え、`x` (カーソル直下だけ) も選択集合を消す。
/// 変形と `:` コマンドはもともと暗黙の対象を取るのでそのまま。ペーストは対象を取らない。
fn aimed_at_selection(edit: Action) -> Action {
    match edit {
        Action::Operate {
            operator, count, ..
        } => Action::Operate {
            operator,
            target: Target::Implicit,
            count,
        },
        Action::Simple {
            action: SimpleAction::DeleteUnderCursor,
            ..
        } => Action::Operate {
            operator: Operator::Delete,
            target: Target::Implicit,
            count: 1,
        },
        other => other,
    }
}

impl Editor {
    /// オペレータを実行する。対象が無ければエラーにし、選択もモードもそのまま残す。
    ///
    /// `count` は目的語が使わなかったカウント ([`Action::Operate`])。`>` `<` の段数になる。
    pub(super) fn apply_operator(
        &mut self,
        operator: Operator,
        target: Target,
        count: u32,
    ) -> RunResult {
        let targets = self.resolve_target(target)?;
        // 対象が決まった時点で選択は役目を終える。vim と同じく、オペレータの実行で
        // 選択は消費され、ノーマルへ戻る。選び直しは `gv` で復元する (§4.3)。
        self.consume_selection();
        // ヤンクはドキュメントを変えないので `.` の対象にしない (vim と同じ)。
        if operator != Operator::Yank {
            self.remember_edit(Action::Operate {
                operator,
                target,
                count,
            });
        }
        match operator {
            Operator::Delete => {
                self.delete_at(&targets);
                DONE
            }
            Operator::Yank => self.yank_at(&targets),
            Operator::BringForward => self.restack(&targets, true, count),
            Operator::SendBackward => self.restack(&targets, false, count),
        }
    }

    /// `>` / `<` — 対象を重なり順で `steps` 段だけ前 / 後ろへ動かす (§4.1)。
    ///
    /// 並び替えは同じ親 (今はレイヤー) の中だけで行い、レイヤーはまたがない。端を越えたら
    /// そこで止まる。対象どうしは追い越さないので、複数を動かしても互いの前後は保たれ、
    /// 先に端で止まったものの手前で次が止まる。1つも動かなければ履歴に積まない
    /// (積むと未保存扱いになる / §9)。
    pub(super) fn restack(&mut self, targets: &[ZIndex], forward: bool, steps: u32) -> RunResult {
        let steps = usize::try_from(steps.max(1)).unwrap_or(usize::MAX);
        // 親ごとに (並び順, ID) を集める。
        let mut by_parent: Vec<(usize, Vec<(usize, ObjectId)>)> = Vec::new();
        for placement in self.placements_at(targets) {
            let entry = (placement.index, placement.object.id);
            match by_parent
                .iter_mut()
                .find(|(parent, _)| *parent == placement.layer)
            {
                Some((_, members)) => members.push(entry),
                None => by_parent.push((placement.layer, vec![entry])),
            }
        }
        let mut moves = Vec::new();
        for (parent, mut members) in by_parent {
            let len = self.document.layers()[parent].objects.len();
            if forward {
                // 前にいるものから動かし、動いた先の1つ手前を次の上限にする。
                members.sort_unstable_by_key(|&(index, _)| std::cmp::Reverse(index));
                let mut limit = len - 1;
                for (from, id) in members {
                    let to = from.saturating_add(steps).min(limit);
                    moves.push(Reposition {
                        id,
                        parent,
                        from,
                        to,
                    });
                    limit = to.saturating_sub(1);
                }
            } else {
                members.sort_unstable_by_key(|&(index, _)| index);
                let mut floor = 0;
                for (from, id) in members {
                    let to = from.saturating_sub(steps).max(floor);
                    moves.push(Reposition {
                        id,
                        parent,
                        from,
                        to,
                    });
                    floor = to + 1;
                }
            }
        }
        // 動かなかった対象は、動いていないほかのものと同じく相対順を保つので、持たなくてよい。
        moves.retain(|m| m.from != m.to);
        if moves.is_empty() {
            return info(if forward {
                "already at the front"
            } else {
                "already at the back"
            });
        }
        self.history.push(
            EditCommand::new(CommandKind::Reorder(moves)),
            &mut self.document,
        );
        DONE
    }

    pub(super) fn placements_at(&self, targets: &[ZIndex]) -> Vec<Placement> {
        targets
            .iter()
            .filter_map(|&z| self.document.placement_at_z(z))
            .collect()
    }

    pub(super) fn delete_at(&mut self, targets: &[ZIndex]) {
        let placements = self.placements_at(targets);
        if placements.is_empty() {
            return;
        }
        self.history.push(
            EditCommand::new(CommandKind::Delete(placements)),
            &mut self.document,
        );
    }

    /// `y` — 対象をレジスタへ控える。
    ///
    /// §4.1 は「クリップボードへ」と書いているが、システムクリップボードとの連携は
    /// SVG 断片の受け渡し形式を決める必要があるので後回しにしてある (§9)。
    pub(super) fn yank_at(&mut self, targets: &[ZIndex]) -> RunResult {
        let objects: Vec<Object> = targets
            .iter()
            .filter_map(|&z| self.document.object_at_z(z).cloned())
            .collect();
        let count = objects.len();
        self.register = Some(Register {
            objects,
            origin: self.cursor,
        });
        info(format!("yanked {count} object(s)"))
    }

    /// `x` — カーソル直下のオブジェクトを削除する (`d` の短縮 / §4.1)。
    pub(super) fn delete_under_cursor(&mut self) -> Result<(), Error> {
        let targets = self.resolve(TargetPolicy::UnderCursor)?;
        self.delete_at(&targets);
        Ok(())
    }

    /// `p` / `P` — レジスタの中身を貼る。
    ///
    /// どちらも「持ち手」をカーソルに合わせて貼り、違うのは持ち手の選び方だけ (§4.1)。
    /// 複数オブジェクトの相対配置はどちらでも保たれる。
    /// 貼ったものは新しい ID を振った別オブジェクトになる。
    pub(super) fn paste(&mut self, handle: PasteHandle) -> Result<(), Error> {
        let Some(register) = self.register.clone() else {
            return Err("register is empty".into());
        };
        let handle_point = match handle {
            PasteHandle::YankOrigin => register.origin,
            // 先頭は z順で最初のオブジェクト。レジスタは z順で詰めてある。
            PasteHandle::Anchor => match register.objects.first() {
                Some(object) => object.anchor(),
                None => return Err("register is empty".into()),
            },
        };
        let delta = self.cursor - handle_point;

        let mut placements = Vec::new();
        for (offset, source) in register.objects.iter().enumerate() {
            let mut object = self.document.new_object(source.shape.clone(), source.style);
            object.translate(delta);
            let mut placement = self.document.append_placement(object);
            // append_placement は挿入前の末尾を返すので、同時に足すぶんだけずらす。
            placement.index += offset;
            placements.push(placement);
        }
        self.history.push(
            EditCommand::new(CommandKind::Insert(placements)),
            &mut self.document,
        );
        Ok(())
    }

    /// 録画中のレジスタ名。ステータスラインに出す (§6)。
    pub fn recording_register(&self) -> Option<char> {
        self.macros.recording
    }

    /// `q` — 録画中なら終了、そうでなければレジスタ名の入力を待つ。
    pub(super) fn toggle_macro_record(&mut self) -> RunResult {
        match self.macros.recording.take() {
            Some(register) => {
                let keys = std::mem::take(&mut self.macros.buffer);
                self.macros.registers.insert(register, keys);
                info(format!("recorded @{register}"))
            }
            None => {
                self.pending = Some(PendingInput::Register(AwaitingRegister::Record));
                DONE
            }
        }
    }

    /// レジスタ名の打鍵を受け取る。
    pub(super) fn take_register_name(&mut self, awaiting: AwaitingRegister, key: Key) -> RunResult {
        let Some(register) = key.register_name() else {
            return Err("register must be a letter or digit".into());
        };
        match awaiting {
            AwaitingRegister::Record => {
                self.macros.recording = Some(register);
                self.macros.buffer.clear();
                DONE
            }
            AwaitingRegister::Play { count } => self.run(Action::PlayMacro { register, count }),
        }
    }

    /// `@<reg>` — 記録した打鍵を流し直す。`<count>@<reg>` なら回数ぶん繰り返す。
    pub(super) fn play_macro(&mut self, register: char, count: u32) -> RunResult {
        let Some(keys) = self.macros.registers.get(&register).cloned() else {
            return Err(format!("register @{register} is empty").into());
        };
        if self.macros.depth >= MACRO_MAX_DEPTH {
            return Err("macro nested too deeply".into());
        }
        // 再生ぜんたいで1つの undo 単位にする (§3.1)。中で何個の編集が起きても
        // `u` 一回で丸ごと戻る。入れ子の `@` は外側のグループに吸収される。
        self.history.begin_group();
        self.macros.depth += 1;
        // 途中でエラーが出たらそこで止める (vim と同じ)。再帰するマクロや回数付きの
        // 再生は、対象が尽きたところのエラーで終わる (§9)。止まるまでの編集は
        // そのまま残り、全体で1つの undo 単位になる。入れ子の `@` のエラーは外側の
        // 再生も止める。
        let mut last = DONE;
        'play: for _ in 0..count.max(1) {
            for key in &keys {
                let result = self.dispatch_key(*key);
                if result.is_err() {
                    last = result;
                    break 'play;
                }
                if result != DONE {
                    last = result;
                }
            }
        }
        self.macros.depth -= 1;
        self.history.end_group();
        last
    }

    /// 直前の編集として覚える。`.` の再生中は上書きしない。
    pub(super) fn remember_edit(&mut self, edit: Action) {
        if !self.repeating {
            self.last_edit = Some(edit);
        }
    }

    /// `.` — 直前の編集を、いまのカーソル位置/選択に対して繰り返す。
    ///
    /// ビジュアルから押したときは選択集合に対して繰り返し (目的語を暗黙の対象へ向け直す)、
    /// 成功したら選択を消費してノーマルへ戻る。ほかのビジュアルでの操作と同じく、失敗したら
    /// ビジュアルと選択はそのまま残る (§4.3)。
    pub(super) fn repeat_last_edit(&mut self) -> RunResult {
        let Some(edit) = self.last_edit.clone() else {
            return Err("nothing to repeat".into());
        };
        let in_visual = self.mode() == Mode::Visual;
        let edit = if in_visual {
            aimed_at_selection(edit)
        } else {
            edit
        };
        self.repeating = true;
        let result = self.run(edit);
        self.repeating = false;
        // 対象を取らない編集 (ペースト) は選択に触れないので、ここで終える。
        if in_visual && result.is_ok() {
            self.consume_selection();
        }
        result
    }

    pub(super) fn undo(&mut self) -> RunResult {
        if self.history.undo(&mut self.document) {
            DONE
        } else {
            info("already at oldest change")
        }
    }

    pub(super) fn redo(&mut self) -> RunResult {
        if self.history.redo(&mut self.document) {
            DONE
        } else {
            info("already at newest change")
        }
    }
}
