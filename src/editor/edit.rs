//! ドキュメントを変える編集とレジスタ — オペレータ、ペースト、`.`、マクロ、undo (§4.1)。

use super::*;

/// ヤンクしたものの控え。
///
/// 祖先のグループの変換を焼き込んだキャンバス座標のまま、z順に並べて保持する。`origin` は
/// ヤンクしたときのカーソルで、`p` の持ち手になる。絶対座標のまま持つので、どの持ち手で
/// 貼っても複数オブジェクトの相対配置は保たれる (§4.1)。
#[derive(Debug, Clone)]
pub(super) struct Register {
    pub(super) nodes: Vec<Node>,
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
        // ヒントの目的語はラベルを待ってから実行する (§4.1)。
        if target == Target::Hint {
            return self.start_operator_hint(operator);
        }
        let targets = self.resolve_target(target)?;
        self.apply_operator_to(operator, &targets, count, target)
    }

    /// 対象が決まったあとのオペレータの実行。ヒントで選んだ1つも同じ処理を通す (§4.1)。
    ///
    /// `remembered` は `.` の対象として覚える目的語。ヒントで選んだときは、再生時に
    /// ラベルを出し直さずカーソル直下を採るので [`Target::Implicit`] になる (§9)。
    pub(super) fn apply_operator_to(
        &mut self,
        operator: Operator,
        targets: &[ObjectId],
        count: u32,
        remembered: Target,
    ) -> RunResult {
        // `c` は打ち直すテキストモードに入るので、選択の消費もそちらで行う。打った文字は
        // `.` で繰り返さない (§4.6)。
        if operator == Operator::Change {
            return self.change(targets);
        }
        // 対象が決まった時点で選択は役目を終える。vim と同じく、オペレータの実行で
        // 選択は消費され、ノーマルへ戻る。選び直しは `gv` で復元する (§4.3)。
        self.consume_selection();
        // ヤンクはドキュメントを変えないので `.` の対象にしない (vim と同じ)。
        if operator != Operator::Yank {
            self.remember_edit(Action::Operate {
                operator,
                target: remembered,
                count,
            });
        }
        match operator {
            Operator::Delete => {
                self.delete_at(targets);
                DONE
            }
            Operator::Yank => self.yank_at(targets),
            Operator::BringForward => self.restack(targets, true, count),
            Operator::SendBackward => self.restack(targets, false, count),
            Operator::Change => unreachable!("c は上で扱った"),
        }
    }

    /// `>` / `<` — 対象を重なり順で `steps` 段だけ前 / 後ろへ動かす (§4.1)。
    ///
    /// 並び替えは同じ親 (グループかレイヤー) の中だけで行い、親はまたがない。端を越えたら
    /// そこで止まる。対象どうしは追い越さないので、複数を動かしても互いの前後は保たれ、
    /// 先に端で止まったものの手前で次が止まる。1つも動かなければ履歴に積まない
    /// (積むと未保存扱いになる / §9)。
    pub(super) fn restack(&mut self, targets: &[ObjectId], forward: bool, steps: u32) -> RunResult {
        let steps = usize::try_from(steps.max(1)).unwrap_or(usize::MAX);
        // 親ごとに (並び順, ID) を集める。
        let mut by_parent: Vec<(ObjectId, Vec<(usize, ObjectId)>)> = Vec::new();
        for &id in targets {
            let Some((parent, index)) = self.document.location(id) else {
                continue;
            };
            let entry = (index, id);
            match by_parent.iter_mut().find(|(p, _)| *p == parent) {
                Some((_, members)) => members.push(entry),
                None => by_parent.push((parent, vec![entry])),
            }
        }
        let mut moves = Vec::new();
        for (parent, mut members) in by_parent {
            let len = self.document.child_count(parent);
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

    /// 対象を消す。子がすべて消えるグループはグループごと消える
    /// ([`Document::placements_for_delete`])。
    pub(super) fn delete_at(&mut self, targets: &[ObjectId]) {
        let placements = self.document.placements_for_delete(targets);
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
    pub(super) fn yank_at(&mut self, targets: &[ObjectId]) -> RunResult {
        // グループとその中身を一緒に選んでいたら、グループだけを控える (中身が二重にならない)。
        let nodes: Vec<Node> = self
            .document
            .outermost(targets)
            .iter()
            .filter_map(|&id| self.document.canvas_node(id))
            .collect();
        let count = nodes.len();
        self.register = Some(Register {
            nodes,
            origin: self.cursor,
        });
        info(format!("yanked {count} object(s)"))
    }

    /// `ids` を、それらの共通の親の中で新しいグループに束ねる (`:group` と作図のまとめ)。
    ///
    /// 取り除いてから入れる2つの編集を1つのコマンドにまとめる。undo はグループを抜いて
    /// 元の居場所へ戻す ([`Document::grouping`])。
    pub(super) fn group_objects(&mut self, ids: &[ObjectId]) -> Result<ObjectId, Error> {
        let (removals, placement) = self.document.grouping(ids)?;
        let group = placement.node.id();
        self.history.push(
            EditCommand::new(CommandKind::Group(vec![
                EditCommand::new(CommandKind::Delete(removals)),
                EditCommand::new(CommandKind::Insert(vec![placement])),
            ])),
            &mut self.document,
        );
        Ok(group)
    }

    /// `:group` — 暗黙の対象 (§3.2) を1つのグループに束ねる (§4.4)。
    pub(super) fn group_targets(&mut self) -> RunResult {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        self.group_objects(&targets)?;
        self.consume_selection();
        DONE
    }

    /// `:ungroup` — 暗黙の対象のグループをほどき、子を親へ戻す (§4.4)。
    ///
    /// 対象がグループならそれを、グループの中のオブジェクトならそれを囲むいちばん内側の
    /// グループをほどく (ノーマルから打てば、カーソル直下の `ag` と同じもの)。図形は画面の上で
    /// 動かない。全体で1つの undo 単位。
    pub(super) fn ungroup_targets(&mut self) -> RunResult {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        let mut groups: Vec<ObjectId> = Vec::new();
        for id in targets {
            let group = match self.document.node(id) {
                Some(Node::Group(_)) => Some(id),
                _ => self.document.enclosing_groups(id).first().copied(),
            };
            if let Some(group) = group
                && !groups.contains(&group)
            {
                groups.push(group);
            }
        }
        if groups.is_empty() {
            return Err("not in a group".into());
        }
        // 外側から順にほどく。内側のグループは外側をほどいたあとも同じ ID で見つかる。
        let groups = self.document.in_z_order(&groups);
        self.consume_selection();
        self.history.begin_group();
        for group in groups {
            if let Some((removal, children)) = self.document.ungrouping(group) {
                self.history.push(
                    EditCommand::new(CommandKind::Group(vec![
                        EditCommand::new(CommandKind::Delete(vec![removal])),
                        EditCommand::new(CommandKind::Insert(children)),
                    ])),
                    &mut self.document,
                );
            }
        }
        self.history.end_group();
        DONE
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
            PasteHandle::Anchor => match register
                .nodes
                .first()
                .and_then(|node| node.anchor(Affine::IDENTITY))
            {
                Some(anchor) => anchor,
                None => return Err("register is empty".into()),
            },
        };
        let delta = self.cursor - handle_point;

        let mut nodes = register.nodes;
        for node in &mut nodes {
            self.document.renumber(node);
            node.translate(delta);
        }
        let placements = self.document.append_placements(nodes);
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
    ///
    /// `"` の枠名待ち (名前つき選択) は、ESC で取り消せる (§4.3)。ビジュアルならその場で
    /// 選択を覚え、ノーマルならさらに `v` を待つ (`"<reg>v` で復元 / §4.1)。
    pub(super) fn take_register_name(&mut self, awaiting: AwaitingRegister, key: Key) -> RunResult {
        let esc = key.code == KeyCode::Esc && !key.ctrl;
        if let AwaitingRegister::SelectionRestore { register } = awaiting {
            // `"<reg>` の直後は `v` だけを受け付ける。
            if esc {
                return DONE;
            }
            if key == Key::char('v') {
                return self.restore_named_selection(register);
            }
            return Err(format!("\"{register}\" must be followed by v").into());
        }
        if esc && awaiting == AwaitingRegister::Selection {
            return DONE;
        }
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
            AwaitingRegister::Selection => {
                if self.mode() == Mode::Visual {
                    self.store_selection(register)
                } else {
                    self.pending =
                        Some(PendingInput::Register(AwaitingRegister::SelectionRestore {
                            register,
                        }));
                    DONE
                }
            }
            AwaitingRegister::SelectionRestore { .. } => unreachable!("上で扱った"),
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
