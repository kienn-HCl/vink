//! キー入力パーサ (仕様書 §5)。
//!
//! `[count] [operator] [count] [motion|textobject]` を解釈する小さなステートマシン。
//! 未確定シーケンスはタイムアウトせず、ESC で明示的に破棄する。

use super::command::{Action, Operator, SimpleAction, Target};
use super::key::{Key, KeyCode};
use super::keymap::{Bind, Keymap, Lookup};
use crate::mode::Mode;

/// 1打鍵を食わせた結果。
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// まだ確定していない。続きの入力を待つ。
    Pending,
    /// 入力が確定した。
    Action(Action),
    /// ESC により未確定の入力を破棄した。
    Cancelled,
    /// どの割り当てにも一致しなかった。溜めていた入力は破棄済み。
    /// 一致しなかったキー列 (カウントも含めて打ったとおり) を添える。
    Unbound(String),
    /// カウントを使わない操作に 2 以上のカウントが付いた。溜めていた入力は破棄済み。
    /// カウントを除いて打ったキー列を添える (§4.1)。
    CountNotAllowed(String),
}

/// 入力の状態機械。
#[derive(Debug, Clone)]
pub struct Parser {
    keymap: Keymap,
    /// オペレータの前に置かれたカウント。
    count1: Option<u32>,
    /// 確定したオペレータ。
    operator: Option<Operator>,
    /// オペレータの後に置かれたカウント。
    count2: Option<u32>,
    /// 割り当てを探索中のキー列。
    keys: Vec<Key>,
    /// 溜めているキーのうち、カウントを除いた列。エラー文に使う (§4.1)。
    typed: Vec<Key>,
    /// showcmd 表示 (§6) 用に、溜めているキーをそのまま並べた文字列。
    display: String,
}

impl Default for Parser {
    fn default() -> Self {
        Self::with_keymap(Keymap::default())
    }
}

impl Parser {
    pub fn with_keymap(keymap: Keymap) -> Self {
        Self {
            keymap,
            count1: None,
            operator: None,
            count2: None,
            keys: Vec::new(),
            typed: Vec::new(),
            display: String::new(),
        }
    }

    /// キーマップ。設定ファイル (M10) が割り当てを足し、読み直しで差し戻す。
    pub fn keymap_mut(&mut self) -> &mut Keymap {
        &mut self.keymap
    }

    /// 入力中のキーシーケンス。ステータスラインの showcmd に出す (§6)。
    pub fn pending_display(&self) -> &str {
        &self.display
    }

    /// 未確定の入力を溜めているか。
    pub fn has_pending(&self) -> bool {
        self.count1.is_some()
            || self.operator.is_some()
            || self.count2.is_some()
            || !self.keys.is_empty()
    }

    /// 溜めている入力をすべて捨てる。
    pub fn reset(&mut self) {
        self.count1 = None;
        self.operator = None;
        self.count2 = None;
        self.keys.clear();
        self.typed.clear();
        self.display.clear();
    }

    /// 1打鍵を食わせる。
    pub fn feed(&mut self, key: Key, mode: Mode) -> Outcome {
        // ESC は溜めている入力の破棄に使う。何も溜まっていなければ普通のキーとして
        // 表を引くので、モード側が `<Esc>` を束縛できる (ドローモードの確定など)。
        if key.code == KeyCode::Esc && !key.ctrl && self.has_pending() {
            self.reset();
            return Outcome::Cancelled;
        }

        // 割り当て探索中でなければ、数字はカウントとして吸う。
        // ただし `0` は、カウントがまだ始まっていなければモーション (行頭) として扱う。
        if self.keys.is_empty()
            && let Some(digit) = key.digit()
        {
            let slot = if self.operator.is_some() {
                &mut self.count2
            } else {
                &mut self.count1
            };
            if slot.is_some() || digit != 0 {
                *slot = Some(slot.unwrap_or(0).saturating_mul(10).saturating_add(digit));
                self.display.push_str(&key.to_string());
                return Outcome::Pending;
            }
        }

        self.keys.push(key);
        self.typed.push(key);
        self.display.push_str(&key.to_string());

        // ノーマルでオペレータが目的語を待っているあいだは、目的語の表を引く (§9)。
        let table = if self.operator.is_some() && mode == Mode::Normal {
            self.keymap.operator_pending()
        } else {
            self.keymap.mode(mode)
        };
        match table.lookup(&self.keys) {
            Lookup::Prefix => Outcome::Pending,
            Lookup::None => self.unbound(),
            Lookup::Bound(bind) => self.apply(bind, mode),
        }
    }

    fn apply(&mut self, bind: Bind, mode: Mode) -> Outcome {
        match bind {
            Bind::Motion(kind) => {
                if let Some(outcome) = self.reject_unused_count(kind.uses_count()) {
                    return outcome;
                }
                let motion = kind.with_count(self.typed_count());
                let action = match self.operator {
                    Some(operator) => Action::Operate {
                        operator,
                        target: Target::Motion(motion),
                        count: 1,
                    },
                    None => Action::Move(motion),
                };
                self.reset();
                Outcome::Action(action)
            }
            Bind::GroupObject => {
                let count = self.effective_count();
                let action = match self.operator {
                    Some(operator) => Action::Operate {
                        operator,
                        target: Target::Group(count),
                        count: 1,
                    },
                    None if mode == Mode::Visual => Action::Simple {
                        action: SimpleAction::SelectGroup,
                        count,
                    },
                    // ノーマルで単独の `ag` は目的語だけで、動詞が無い。
                    None => return self.unbound(),
                };
                self.reset();
                Outcome::Action(action)
            }
            Bind::LayerObject => {
                if let Some(outcome) = self.reject_unused_count(false) {
                    return outcome;
                }
                let action = match self.operator {
                    Some(operator) => Action::Operate {
                        operator,
                        target: Target::Layer,
                        count: 1,
                    },
                    None if mode == Mode::Visual => Action::Simple {
                        action: SimpleAction::SelectLayer,
                        count: 1,
                    },
                    // ノーマルで単独の `al` は目的語だけで、動詞が無い。
                    None => return self.unbound(),
                };
                self.reset();
                Outcome::Action(action)
            }
            Bind::Operator(operator) => {
                // ビジュアルモードでは選択が既にできているので、オペレータは
                // 目的語を待たずにその場で実行される (§4.3)。
                if mode == Mode::Visual {
                    if let Some(outcome) = self.reject_unused_count(operator.uses_count()) {
                        return outcome;
                    }
                    let count = self.effective_count();
                    self.reset();
                    return Outcome::Action(Action::Operate {
                        operator,
                        target: Target::Implicit,
                        count,
                    });
                }
                match self.operator {
                    // 同じオペレータを重ねると目的語を省略した形になり、暗黙の対象
                    // (ノーマルモードではカーソル直下) を採る。vim の `dd` と同型 (§3.2)。
                    // カウントは目的語が使わないので、`>` `<` ではそのまま操作に渡す (`3>>`)。
                    Some(pending) if pending == operator => {
                        if let Some(outcome) = self.reject_unused_count(operator.uses_count()) {
                            return outcome;
                        }
                        let count = self.effective_count();
                        self.reset();
                        return Outcome::Action(Action::Operate {
                            operator,
                            target: Target::Implicit,
                            count,
                        });
                    }
                    // 種類の違うオペレータの重ね掛けは意味を持たない。
                    Some(_) => return self.unbound(),
                    None => {}
                }
                self.operator = Some(operator);
                self.keys.clear();
                Outcome::Pending
            }
            Bind::Simple(action) => {
                if let Some(operator) = self.operator {
                    // オペレータの目的語になる単発動作は `f` だけ (§4.1)。`F` などは
                    // 目的語にしない。
                    if action != SimpleAction::Hint {
                        return self.unbound();
                    }
                    if let Some(outcome) = self.reject_unused_count(action.uses_count()) {
                        return outcome;
                    }
                    self.reset();
                    return Outcome::Action(Action::Operate {
                        operator,
                        target: Target::Hint,
                        count: 1,
                    });
                }
                if let Some(outcome) = self.reject_unused_count(action.uses_count()) {
                    return outcome;
                }
                let count = self.effective_count();
                self.reset();
                Outcome::Action(Action::Simple { action, count })
            }
            // 引数まで決まった操作。カウントは取らない。
            Bind::Action(action) => {
                if self.operator.is_some() {
                    return self.unbound();
                }
                if let Some(outcome) = self.reject_unused_count(false) {
                    return outcome;
                }
                self.reset();
                Outcome::Action(action)
            }
        }
    }

    /// カウントを使わない操作に 2 以上が付いていれば、実行せずにエラーを返す (§4.1)。
    /// 使うかどうかは語彙の側 ([`MotionKind::uses_count`] など) が決める。
    fn reject_unused_count(&mut self, uses_count: bool) -> Option<Outcome> {
        (!uses_count && self.effective_count() > 1).then(|| self.count_not_allowed())
    }

    /// カウントを使わない操作に 2 以上のカウントが付いた。溜めていた入力を捨て、
    /// カウントを除いたキー列を添えて返す。
    fn count_not_allowed(&mut self) -> Outcome {
        let keys: String = self.typed.iter().map(Key::to_string).collect();
        self.reset();
        Outcome::CountNotAllowed(keys)
    }

    /// 溜めていた入力を捨て、一致しなかったキー列を添えて返す。
    fn unbound(&mut self) -> Outcome {
        let keys = std::mem::take(&mut self.display);
        self.reset();
        Outcome::Unbound(keys)
    }

    /// 打たれたカウント。どこにも打たれていなければ `None`。
    ///
    /// `gg` と `{N}gg` のように、カウントの有無で意味が変わるモーションに渡す。
    fn typed_count(&self) -> Option<u32> {
        (self.count1.is_some() || self.count2.is_some()).then(|| self.effective_count())
    }

    /// オペレータ前後のカウントは掛け合わせる (vim の `2d3w` = 6個ぶん と同じ)。
    fn effective_count(&self) -> u32 {
        self.count1
            .unwrap_or(1)
            .saturating_mul(self.count2.unwrap_or(1))
            .max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::command::{Motion, SimpleAction};

    /// 文字列をノーマルモードで順に食わせ、最後の結果を返す。
    fn feed(s: &str) -> Outcome {
        let mut parser = Parser::default();
        feed_into(&mut parser, s)
    }

    fn feed_into(parser: &mut Parser, s: &str) -> Outcome {
        let mut last = Outcome::Pending;
        for key in Key::parse_seq(s).unwrap() {
            last = parser.feed(key, Mode::Normal);
        }
        last
    }

    /// 指定したモードで順に食わせ、最後の結果を返す。
    fn feed_in_mode(s: &str, mode: Mode) -> Outcome {
        let mut parser = Parser::default();
        let mut last = Outcome::Pending;
        for key in Key::parse_seq(s).unwrap() {
            last = parser.feed(key, mode);
        }
        last
    }

    fn motion(s: &str) -> Motion {
        match feed(s) {
            Outcome::Action(Action::Move(m)) => m,
            other => panic!("モーションが確定しなかった: {other:?}"),
        }
    }

    #[test]
    fn カウント無しのモーションは1になる() {
        assert_eq!(motion("h"), Motion::Left(1));
        assert_eq!(motion("j"), Motion::Down(1));
        assert_eq!(motion("k"), Motion::Up(1));
        assert_eq!(motion("l"), Motion::Right(1));
    }

    #[test]
    fn カウント前置が反映される() {
        assert_eq!(motion("10j"), Motion::Down(10));
        assert_eq!(motion("3h"), Motion::Left(3));
    }

    #[test]
    fn 複数桁のカウントを積み上げる() {
        // 途中の 0 は行頭モーションではなく数字として扱う
        assert_eq!(motion("100l"), Motion::Right(100));
        assert_eq!(motion("205k"), Motion::Up(205));
    }

    #[test]
    fn 単独の0は行頭モーション() {
        assert_eq!(motion("0"), Motion::LineStart);
        assert_eq!(motion("$"), Motion::LineEnd);
    }

    #[test]
    fn 複数キーのモーションを確定できる() {
        assert_eq!(motion("gg"), Motion::ColumnStart);
        assert_eq!(motion("G"), Motion::ColumnEnd);
    }

    #[test]
    fn 途中のキーは未確定を返す() {
        let mut parser = Parser::default();
        assert_eq!(feed_into(&mut parser, "1"), Outcome::Pending);
        assert_eq!(feed_into(&mut parser, "0"), Outcome::Pending);
        assert_eq!(parser.pending_display(), "10");
        assert_eq!(
            feed_into(&mut parser, "j"),
            Outcome::Action(Action::Move(Motion::Down(10)))
        );
        // 確定したら状態は空になる
        assert!(!parser.has_pending());
        assert_eq!(parser.pending_display(), "");
    }

    #[test]
    fn カウントを取らないモーションに2以上を付けるとエラー() {
        for (keys, name) in [
            ("5$", "$"),
            ("3H", "H"),
            ("2g0", "g0"),
            ("3M", "M"),
            ("3L", "L"),
            ("2gm", "gm"),
            ("2g$", "g$"),
        ] {
            assert_eq!(feed(keys), Outcome::CountNotAllowed(name.into()), "{keys}");
        }
        // 1 は通す (§4.1)。
        assert_eq!(motion("1$"), Motion::LineEnd);
    }

    #[test]
    fn カウント付きのggと大文字gは行番号になる() {
        // vim の `{N}G` `{N}gg` と同じく、どちらも N 行目へ (§9)。
        assert_eq!(motion("10gg"), Motion::Row(10));
        assert_eq!(motion("10G"), Motion::Row(10));
        // カウントが無ければ端
        assert_eq!(motion("gg"), Motion::ColumnStart);
        assert_eq!(motion("G"), Motion::ColumnEnd);
    }

    #[test]
    fn 縦棒は列番号を取る() {
        assert_eq!(motion("12|"), Motion::Column(12));
        assert_eq!(motion("|"), Motion::Column(0), "カウント無しは左端");
    }

    #[test]
    fn オペレータ前後のカウントは行番号でも掛け合わされる() {
        assert_eq!(
            feed("2d3G"),
            Outcome::Action(Action::Operate {
                operator: Operator::Delete,
                target: Target::Motion(Motion::Row(6)),
                count: 1,
            })
        );
    }

    #[test]
    fn オペレータはモーションを目的語に取る() {
        assert_eq!(
            feed("dw"),
            Outcome::Action(Action::Operate {
                operator: Operator::Delete,
                target: Target::Motion(Motion::NextObject(1)),
                count: 1,
            })
        );
    }

    #[test]
    fn オペレータ前後のカウントは掛け合わされる() {
        assert_eq!(
            feed("2d3w"),
            Outcome::Action(Action::Operate {
                operator: Operator::Delete,
                target: Target::Motion(Motion::NextObject(6)),
                count: 1,
            })
        );
        assert_eq!(
            feed("y3j"),
            Outcome::Action(Action::Operate {
                operator: Operator::Yank,
                target: Target::Motion(Motion::Down(3)),
                count: 1,
            })
        );
    }

    #[test]
    fn オペレータ待ちの間は未確定() {
        let mut parser = Parser::default();
        assert_eq!(feed_into(&mut parser, "2d"), Outcome::Pending);
        assert!(parser.has_pending());
        assert_eq!(parser.pending_display(), "2d");
    }

    #[test]
    fn 単発動作を確定できる() {
        assert_eq!(
            feed("u"),
            Outcome::Action(Action::Simple {
                action: SimpleAction::Undo,
                count: 1,
            })
        );
        assert_eq!(
            feed("<C-r>"),
            Outcome::Action(Action::Simple {
                action: SimpleAction::Redo,
                count: 1,
            })
        );
        assert_eq!(
            feed("x"),
            Outcome::Action(Action::Simple {
                action: SimpleAction::DeleteUnderCursor,
                count: 1,
            })
        );
    }

    #[test]
    fn escで未確定の入力を破棄する() {
        let mut parser = Parser::default();
        assert_eq!(feed_into(&mut parser, "2d3"), Outcome::Pending);
        assert_eq!(feed_into(&mut parser, "<Esc>"), Outcome::Cancelled);
        assert!(!parser.has_pending());
        // 破棄後は次の入力が素の状態から始まる
        assert_eq!(
            feed_into(&mut parser, "j"),
            Outcome::Action(Action::Move(Motion::Down(1)))
        );
    }

    #[test]
    fn 何も溜まっていないescは表を引く() {
        // パーサは ESC を握り潰さないので、モードごとに別の意味を割り当てられる。
        // 変形中は確定。ノーマルモードの表には無いので何も起きない。
        let mut parser = Parser::default();
        assert_eq!(
            parser.feed(Key::parse_seq("<Esc>").unwrap()[0], Mode::Transform),
            Outcome::Action(Action::Simple {
                action: SimpleAction::ConfirmTransform,
                count: 1,
            })
        );
        assert_eq!(
            feed_into(&mut parser, "<Esc>"),
            Outcome::Unbound("<Esc>".into())
        );
    }

    #[test]
    fn 未割り当てのキーで状態が破棄される() {
        let mut parser = Parser::default();
        assert_eq!(feed_into(&mut parser, "3"), Outcome::Pending);
        assert_eq!(feed_into(&mut parser, "Z"), Outcome::Unbound("3Z".into()));
        assert!(!parser.has_pending());
    }

    #[test]
    fn 未割り当ての複数キーは打ったキー列を添える() {
        // `z` は `zz` などの接頭辞なので待つ。続きが表に無ければそこで確定する。
        let mut parser = Parser::default();
        assert_eq!(feed_into(&mut parser, "z"), Outcome::Pending);
        assert_eq!(feed_into(&mut parser, "q"), Outcome::Unbound("zq".into()));
        assert_eq!(parser.pending_display(), "");
    }

    #[test]
    fn 未確定シーケンスはタイムアウトしない() {
        // 状態は打鍵でしか変化しない。時間経過の概念を持たないことをここで固定する (§5)。
        let mut parser = Parser::default();
        feed_into(&mut parser, "12");
        assert!(parser.has_pending());
        assert_eq!(parser.pending_display(), "12");
    }

    #[test]
    fn 極端なカウントでも破綻しない() {
        // 飽和して u32 の上限で止まる。パニックしないことが要件。
        assert_eq!(motion("99999999999999j"), Motion::Down(u32::MAX));
    }

    #[test]
    fn 同じオペレータの重ね掛けは暗黙の対象を採る() {
        // vim の `dd` `yy` と同型。目的語を省略した形 (§3.2)。
        assert_eq!(
            feed("dd"),
            Outcome::Action(Action::Operate {
                operator: Operator::Delete,
                target: Target::Implicit,
                count: 1,
            })
        );
        assert_eq!(
            feed("yy"),
            Outcome::Action(Action::Operate {
                operator: Operator::Yank,
                target: Target::Implicit,
                count: 1,
            })
        );
    }

    #[test]
    fn 目的語を省いた形ではカウントが操作に渡る() {
        // `3>>` は3段前へ。目的語がカウントを使わないので操作が受け取る (§4.1)。
        assert_eq!(
            feed("3>>"),
            Outcome::Action(Action::Operate {
                operator: Operator::BringForward,
                target: Target::Implicit,
                count: 3,
            })
        );
        // モーションを取ればカウントはモーションが使う
        assert_eq!(
            feed("2<lt>3w"),
            Outcome::Action(Action::Operate {
                operator: Operator::SendBackward,
                target: Target::Motion(Motion::NextObject(6)),
                count: 1,
            })
        );
        // ビジュアルでは選択が目的語なので、カウントは操作に渡る
        let mut parser = Parser::default();
        for key in Key::parse_seq("2").unwrap() {
            parser.feed(key, Mode::Visual);
        }
        assert_eq!(
            parser.feed(Key::char('>'), Mode::Visual),
            Outcome::Action(Action::Operate {
                operator: Operator::BringForward,
                target: Target::Implicit,
                count: 2,
            })
        );
    }

    #[test]
    fn 種類の違うオペレータの重ね掛けは破棄される() {
        let mut parser = Parser::default();
        assert_eq!(feed_into(&mut parser, "dy"), Outcome::Unbound("dy".into()));
        assert!(!parser.has_pending());
    }

    #[test]
    fn ノーマルのaは動詞でオペレータの後ろのagは目的語() {
        assert_eq!(
            feed("a"),
            Outcome::Action(Action::Simple {
                action: SimpleAction::Append,
                count: 1,
            })
        );
        for (keys, operator) in [("dag", Operator::Delete), ("c2ag", Operator::Change)] {
            let expected_count = if keys == "c2ag" { 2 } else { 1 };
            assert_eq!(
                feed(keys),
                Outcome::Action(Action::Operate {
                    operator,
                    target: Target::Group(expected_count),
                    count: 1,
                }),
                "{keys}"
            );
        }
        assert_eq!(
            feed("cc"),
            Outcome::Action(Action::Operate {
                operator: Operator::Change,
                target: Target::Implicit,
                count: 1,
            })
        );
    }

    #[test]
    fn alはオペレータの目的語になる() {
        for (keys, operator) in [
            ("dal", Operator::Delete),
            ("yal", Operator::Yank),
            (">al", Operator::BringForward),
            ("<lt>al", Operator::SendBackward),
            ("cal", Operator::Change),
        ] {
            assert_eq!(
                feed(keys),
                Outcome::Action(Action::Operate {
                    operator,
                    target: Target::Layer,
                    count: 1,
                }),
                "{keys}"
            );
        }
    }

    #[test]
    fn オペレータの後ろのfはヒントの目的語になる() {
        for (keys, operator) in [
            ("df", Operator::Delete),
            ("yf", Operator::Yank),
            (">f", Operator::BringForward),
            ("<lt>f", Operator::SendBackward),
            ("cf", Operator::Change),
        ] {
            assert_eq!(
                feed(keys),
                Outcome::Action(Action::Operate {
                    operator,
                    target: Target::Hint,
                    count: 1,
                }),
                "{keys}"
            );
        }
    }

    #[test]
    fn オペレータの後ろのfにカウントを付けるとエラー() {
        for (keys, name) in [("d3f", "df"), ("3df", "df"), ("3>f", ">f")] {
            assert_eq!(feed(keys), Outcome::CountNotAllowed(name.into()), "{keys}");
        }
    }

    #[test]
    fn 大文字のfはオペレータの目的語にならない() {
        // 注目点を指す `F` は目的語にならない (§4.1)。
        assert_eq!(feed("dF"), Outcome::Unbound("dF".into()));
    }

    #[test]
    fn alにカウントを付けるとエラー() {
        // `al` はカウントを取らない (§4.1)。カウントを除いたキー列で知らせる。
        for keys in ["d2al", "2dal", "2d3al"] {
            assert_eq!(feed(keys), Outcome::CountNotAllowed("dal".into()), "{keys}");
        }
        // 1 は通す。
        assert_eq!(
            feed("1dal"),
            Outcome::Action(Action::Operate {
                operator: Operator::Delete,
                target: Target::Layer,
                count: 1,
            })
        );
        // ビジュアルの `2al` も同じ。
        let mut parser = Parser::default();
        parser.feed(Key::char('2'), Mode::Visual);
        assert_eq!(parser.feed(Key::char('a'), Mode::Visual), Outcome::Pending);
        assert_eq!(
            parser.feed(Key::char('l'), Mode::Visual),
            Outcome::CountNotAllowed("al".into())
        );
    }

    #[test]
    fn カウントを使う操作には2を前置できる() {
        for keys in [
            "2h",
            "2j",
            "2k",
            "2l",
            "2w",
            "2b",
            "2e",
            "2gg",
            "2G",
            "2|",
            "2dw",
            "d2w",
            "2d2gg",
            "2>>",
            "2<lt><lt>",
            "2<C-o>",
            "2<C-i>",
            "2zi",
            "2zo",
            "2@",
        ] {
            assert!(
                matches!(feed(keys), Outcome::Action(_)),
                "{keys}: {:?}",
                feed(keys)
            );
        }
        // `ag` はオペレータの目的語でもビジュアルでも段数を取る。
        assert!(matches!(feed("d2ag"), Outcome::Action(_)));
        assert!(matches!(feed("2dag"), Outcome::Action(_)));
        assert!(matches!(
            feed_in_mode("2ag", Mode::Visual),
            Outcome::Action(_)
        ));
        // ビジュアルの `>` `<` は段数。
        assert!(matches!(
            feed_in_mode("2>", Mode::Visual),
            Outcome::Action(_)
        ));
        // 変形中の hjkl と `+` `-` は量の倍数。
        for keys in ["2h", "2j", "2k", "2l", "2+", "2-"] {
            assert!(
                matches!(feed_in_mode(keys, Mode::Transform), Outcome::Action(_)),
                "{keys}"
            );
        }
    }

    #[test]
    fn カウントを使わない操作に2を前置するとエラー() {
        for (keys, name) in [
            ("2dd", "dd"),
            ("2yy", "yy"),
            ("2cc", "cc"),
            ("2x", "x"),
            ("2p", "p"),
            ("2P", "P"),
            ("2u", "u"),
            ("2<C-r>", "<C-r>"),
            ("2.", "."),
            ("2i", "i"),
            ("2a", "a"),
            ("2t", "t"),
            ("2o", "o"),
            ("2B", "B"),
            ("2~", "~"),
            ("2f", "f"),
            ("2F", "F"),
            ("2v", "v"),
            ("2<C-v>", "<C-v>"),
            ("2gv", "gv"),
            ("2\"", "\""),
            ("2q", "q"),
            ("2:", ":"),
            ("2m", "m"),
            ("2s", "s"),
            ("2r", "r"),
            ("2S", "S"),
            ("2R", "R"),
            ("2zz", "zz"),
            ("2zr", "zr"),
            ("2zg", "zg"),
            ("2>al", ">al"),
            ("2d$", "d$"),
            ("d2$", "d$"),
            ("2d0", "d0"),
            ("2dH", "dH"),
            ("2dM", "dM"),
            ("2dL", "dL"),
            ("2dg0", "dg0"),
            ("2dgm", "dgm"),
            ("2dg$", "dg$"),
        ] {
            assert_eq!(feed(keys), Outcome::CountNotAllowed(name.into()), "{keys}");
        }
        // ビジュアルのオペレータと `al`。
        for (keys, name) in [("2d", "d"), ("2y", "y"), ("2c", "c"), ("2al", "al")] {
            assert_eq!(
                feed_in_mode(keys, Mode::Visual),
                Outcome::CountNotAllowed(name.into()),
                "{keys}"
            );
        }
        // ドローと点の編集と変形中の確定。
        for (keys, mode, name) in [
            ("2<Space>", Mode::Draw, "<Space>"),
            ("2<CR>", Mode::Draw, "<CR>"),
            ("2<BS>", Mode::Draw, "<BS>"),
            ("2P", Mode::Draw, "P"),
            ("2c", Mode::Points, "c"),
            ("2<CR>", Mode::Transform, "<CR>"),
        ] {
            assert_eq!(
                feed_in_mode(keys, mode),
                Outcome::CountNotAllowed(name.into()),
                "{mode:?} {keys}"
            );
        }
    }

    #[test]
    fn 設定で割り当てた操作にカウントを前置するとエラー() {
        // `vink.map` は `Bind::Action` を足す。カウントは取らない (§4.5)。
        let mut keymap = Keymap::default();
        keymap
            .bind(
                Mode::Normal,
                "Z",
                Bind::Action(Action::Ex("fill none".into())),
            )
            .unwrap();
        let mut parser = Parser::with_keymap(keymap);
        assert_eq!(
            feed_into(&mut parser, "2Z"),
            Outcome::CountNotAllowed("Z".into())
        );
        // 1 は通す。
        assert!(matches!(feed_into(&mut parser, "1Z"), Outcome::Action(_)));
    }

    #[test]
    fn ダブルクォートは名前つき選択を始める() {
        for mode in [Mode::Normal, Mode::Visual] {
            let mut parser = Parser::default();
            assert_eq!(
                parser.feed(Key::char('"'), mode),
                Outcome::Action(Action::Simple {
                    action: SimpleAction::NamedSelection,
                    count: 1,
                }),
                "{mode:?}"
            );
        }
    }
}
