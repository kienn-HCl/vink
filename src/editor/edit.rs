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

impl Editor {
    /// オペレータを実行する。対象が無ければエラーにし、選択もモードもそのまま残す。
    pub(super) fn apply_operator(&mut self, operator: Operator, target: Target) -> RunResult {
        let targets = self.resolve_target(target)?;
        // 対象が決まった時点で選択は役目を終える。vim と同じく、オペレータの実行で
        // 選択は消費され、ノーマルへ戻る。選び直しは `gv` で復元する (§4.3)。
        self.consume_selection();
        match operator {
            Operator::Delete => {
                // ヤンクはドキュメントを変えないので `.` の対象にしない (vim と同じ)。
                self.remember_edit(Action::Operate { operator, target });
                self.delete_at(&targets);
                DONE
            }
            Operator::Yank => self.yank_at(&targets),
        }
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
    pub(super) fn repeat_last_edit(&mut self) -> RunResult {
        let Some(edit) = self.last_edit.clone() else {
            return Err("nothing to repeat".into());
        };
        self.repeating = true;
        let result = self.run(edit);
        self.repeating = false;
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
