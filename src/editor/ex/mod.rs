//! コマンドラインモード (§4.4) — `:` コマンドの登録表と、その処理。
//!
//! `:` コマンドは [`EX_COMMANDS`] の1行が名前・引数の種類・処理をまとめて持つ。
//! 実行も補完もこの表を引くので、表に無いコマンドは補完にも出ない。`:set` の設定も
//! 同じく [`VALUE_SETTINGS`] と [`Display::ALL`] から引く。
//!
//! ここには登録表と、行の入力・実行だけを置く。各コマンドの処理は、`file.rs` (読み書きと終了)、
//! `canvas.rs` (キャンバスと画像)、`object.rs` (図形と文字)、`layer.rs`、`set.rs` に分け、
//! 引数の読み方は `value.rs` にまとめてある。

use super::{Action, CommandReturn, DONE, Editor, ModeState, RunResult};
use crate::cmdline::{self, ArgKind, Vocabulary};
use crate::input::key::{Key, KeyCode};
use crate::input::{Display, TransformVerb};
use crate::text;

mod canvas;
mod file;
mod layer;
mod object;
mod set;
mod value;

use layer::LayerFlag;
pub(super) use layer::layer_marks;
pub(super) use set::BoolOption;
use set::VALUE_SETTINGS;
pub(super) use value::parse_color;

/// `:` コマンド1つ。
pub struct ExCommand {
    pub name: &'static str,
    /// 引数の種類。補完が候補を選ぶのに使う。
    pub arg: ArgKind,
    /// 暗黙の対象 (§3.2) を変える編集か。成功したら `.` の対象として覚える (§4.1)。
    ///
    /// `.` は対象を解決し直すので、別の図形へ移って押せばそちらに効く。`:set` (ペン) や
    /// `:w` `:e` はドキュメントの中身を変えないので覚えない (vim がヤンクを `.` の対象に
    /// しないのと同じ)。`:resize` は対象を取らず、繰り返しても同じ大きさになるだけなので
    /// これも覚えない。
    repeatable: bool,
    /// 処理。引数は名前の後ろの文字列 (前後の空白を除いたもの、無ければ `None`)。
    run: fn(&mut Editor, Option<&str>) -> RunResult,
}

/// `:` で実行できるコマンドの登録表 (§4.4)。
///
/// コマンドを足すときはここに1行足す。実行と補完の両方がこの表を引く。
pub const EX_COMMANDS: &[ExCommand] = &[
    ExCommand {
        name: "w",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.write(arg, false),
    },
    ExCommand {
        name: "w!",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.write(arg, true),
    },
    ExCommand {
        name: "wq",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.write_and_quit(arg, false),
    },
    ExCommand {
        name: "wq!",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.write_and_quit(arg, true),
    },
    // `:x` は `:wq` の別名 (§4.4)。
    ExCommand {
        name: "x",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.write_and_quit(arg, false),
    },
    ExCommand {
        name: "x!",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.write_and_quit(arg, true),
    },
    ExCommand {
        name: "q",
        arg: ArgKind::None,
        repeatable: false,
        run: |editor, _| editor.request_quit(false),
    },
    ExCommand {
        name: "q!",
        arg: ArgKind::None,
        repeatable: false,
        run: |editor, _| editor.request_quit(true),
    },
    ExCommand {
        name: "e",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.edit_file(arg, false),
    },
    ExCommand {
        name: "e!",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.edit_file(arg, true),
    },
    ExCommand {
        name: "enew",
        arg: ArgKind::None,
        repeatable: false,
        run: |editor, _| editor.new_document(false),
    },
    ExCommand {
        name: "enew!",
        arg: ArgKind::None,
        repeatable: false,
        run: |editor, _| editor.new_document(true),
    },
    // 画像をカーソルの位置へ置く (M12)。ドキュメントを変えるが、暗黙の対象を取らないので
    // `.` の対象にしない (`:resize` と同じ)。
    ExCommand {
        name: "image",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.insert_image(arg),
    },
    // 文字を置く (M13)。カーソルの位置が1行目のベースラインの始まりになる。対象を取らないので
    // `.` の対象にしない (`:image` と同じ)。
    ExCommand {
        name: "text",
        arg: ArgKind::Text,
        repeatable: false,
        run: |editor, arg| editor.insert_text(arg),
    },
    // 既にある文字のフォントと大きさ (M13)。`:fill` と同じく暗黙の対象に効く。
    ExCommand {
        name: "font",
        arg: ArgKind::Font,
        repeatable: true,
        run: |editor, arg| editor.set_font(arg),
    },
    ExCommand {
        name: "fontsize",
        arg: ArgKind::Value,
        repeatable: true,
        run: |editor, arg| editor.set_font_size(arg),
    },
    // トレース用の下敷きを敷く・外す (M12)。対象を取らないので `.` の対象にしない。
    ExCommand {
        name: "background",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.set_background(arg),
    },
    ExCommand {
        name: "nobackground",
        arg: ArgKind::None,
        repeatable: false,
        run: |editor, _| editor.remove_background(),
    },
    // 設定ファイルを読み直す (M10)。引数があればそのファイルを今の状態に足して読む。
    ExCommand {
        name: "source",
        arg: ArgKind::Path,
        repeatable: false,
        run: |editor, arg| editor.source(arg),
    },
    ExCommand {
        name: "set",
        arg: ArgKind::Setting,
        repeatable: false,
        run: |editor, arg| editor.set_option(arg),
    },
    ExCommand {
        name: "fill",
        arg: ArgKind::Value,
        repeatable: true,
        run: |editor, arg| editor.set_fill(arg),
    },
    ExCommand {
        name: "stroke",
        arg: ArgKind::Value,
        repeatable: true,
        run: |editor, arg| editor.set_stroke(arg),
    },
    ExCommand {
        name: "resize",
        arg: ArgKind::Value,
        repeatable: false,
        run: |editor, arg| editor.resize_canvas(arg),
    },
    // レイヤー (§4.4)。一覧と切り替え。ドキュメントの中身を変えないので `.` の対象にしない。
    ExCommand {
        name: "layer",
        arg: ArgKind::Value,
        repeatable: false,
        run: |editor, arg| editor.layer(arg),
    },
    // 暗黙の対象を別のレイヤーへ移す (§4.4)。既定のキーは無い。
    ExCommand {
        name: "tolayer",
        arg: ArgKind::Value,
        repeatable: true,
        run: |editor, arg| editor.move_to_layer(arg),
    },
    // レイヤーそのものの編集 (§4.4)。暗黙の対象を取らないので `.` の対象にしない。
    ExCommand {
        name: "layermove",
        arg: ArgKind::Value,
        repeatable: false,
        run: |editor, arg| editor.reorder_layer(arg),
    },
    ExCommand {
        name: "layername",
        arg: ArgKind::Text,
        repeatable: false,
        run: |editor, arg| editor.rename_layer(arg),
    },
    ExCommand {
        name: "layerdelete",
        arg: ArgKind::Value,
        repeatable: false,
        run: |editor, arg| editor.delete_layer(arg),
    },
    ExCommand {
        name: "layerhide",
        arg: ArgKind::Value,
        repeatable: false,
        run: |editor, arg| editor.change_layer_flag(arg, LayerFlag::Hidden, true),
    },
    ExCommand {
        name: "layershow",
        arg: ArgKind::Value,
        repeatable: false,
        run: |editor, arg| editor.change_layer_flag(arg, LayerFlag::Hidden, false),
    },
    ExCommand {
        name: "layerlock",
        arg: ArgKind::Value,
        repeatable: false,
        run: |editor, arg| editor.change_layer_flag(arg, LayerFlag::Locked, true),
    },
    ExCommand {
        name: "layerunlock",
        arg: ArgKind::Value,
        repeatable: false,
        run: |editor, arg| editor.change_layer_flag(arg, LayerFlag::Locked, false),
    },
    // グループ (§4.4)。既定のキーは無い。設定ファイルの `vink.map` で割り当てる。
    ExCommand {
        name: "group",
        arg: ArgKind::None,
        repeatable: true,
        run: |editor, _| editor.group_targets(),
    },
    ExCommand {
        name: "ungroup",
        arg: ArgKind::None,
        repeatable: true,
        run: |editor, _| editor.ungroup_targets(),
    },
    // 数値指定の変形。基準点は対話版の大文字と同じく対象自身の中心。
    ExCommand {
        name: "move",
        arg: ArgKind::Value,
        repeatable: true,
        run: |editor, arg| editor.command_transform(TransformVerb::Move, arg),
    },
    ExCommand {
        name: "scale",
        arg: ArgKind::Value,
        repeatable: true,
        run: |editor, arg| editor.command_transform(TransformVerb::ScaleAtCenter, arg),
    },
    ExCommand {
        name: "rotate",
        arg: ArgKind::Value,
        repeatable: true,
        run: |editor, arg| editor.command_transform(TransformVerb::RotateAtCenter, arg),
    },
];

/// 補完の材料。登録表から作るので、表に無いものは候補に出ない。
pub fn vocabulary() -> Vocabulary {
    let mut settings: Vec<String> = Vec::new();
    for display in Display::ALL {
        let name = display.name();
        settings.extend([name.to_owned(), format!("no{name}"), format!("{name}!")]);
    }
    settings.extend(VALUE_SETTINGS.iter().map(|s| format!("{}=", s.name)));
    settings.sort();
    let mut commands: Vec<(String, ArgKind)> = EX_COMMANDS
        .iter()
        .map(|c| (c.name.to_owned(), c.arg))
        .collect();
    commands.sort_by(|a, b| a.0.cmp(&b.0));
    Vocabulary {
        commands,
        settings,
        fonts: text::families(),
    }
}

impl Editor {
    /// `:` — コマンドラインに入る。ノーマルとビジュアルからだけ入れる。
    ///
    /// ビジュアルからなら選択集合を持ったまま入る。実行すると `:fill` などの対象に
    /// なって消費され、`ESC` で抜ければ選択を保ってビジュアルへ戻る (§4.3)。
    pub(super) fn open_command_line(&mut self) {
        let return_to = match std::mem::replace(&mut self.state, ModeState::Normal) {
            ModeState::Normal => CommandReturn::Normal,
            ModeState::Visual(visual) => CommandReturn::Visual(visual),
            other => {
                self.state = other;
                return;
            }
        };
        self.state = ModeState::Command { return_to };
        self.command_line.open();
    }

    /// 実行せずにコマンドラインを抜け、入る前のモードへ戻る。
    pub(super) fn leave_command_line(&mut self) {
        if !matches!(self.state, ModeState::Command { .. }) {
            return;
        }
        if let ModeState::Command { return_to } =
            std::mem::replace(&mut self.state, ModeState::Normal)
        {
            self.state = match return_to {
                CommandReturn::Normal => ModeState::Normal,
                CommandReturn::Visual(visual) => ModeState::Visual(visual),
            };
        }
    }

    pub(super) fn feed_command_line(&mut self, key: Key) -> RunResult {
        match (key.code, key.ctrl) {
            (KeyCode::Esc, _) => {
                self.command_line.clear();
                self.leave_command_line();
            }
            (KeyCode::Enter, _) => {
                let line = self.command_line.take();
                let result = self.run(Action::Ex(line));
                // まだコマンドラインにいるなら、実行したコマンドはモードを変えなかった。
                // 成功なら選択を消費してノーマルへ (vim と同じく、`:` の実行でビジュアルは
                // 終わる)。失敗なら入る前へ戻し、選択を保ったまま打ち直せるようにする。
                if let ModeState::Command { .. } = self.state {
                    if result.is_err() {
                        self.leave_command_line();
                    } else {
                        self.consume_selection();
                    }
                }
                return result;
            }
            (KeyCode::Backspace, _) => {
                // 空の状態でさらに消すと、コマンドライン自体を抜ける (vim と同じ)。
                if !self.command_line.backspace() {
                    self.leave_command_line();
                }
            }
            // 履歴。打ちかけの文字列を接頭辞として絞り込む (§4.4)。
            (KeyCode::Up, _) | (KeyCode::Char('p'), true) => self.command_line.browse(true),
            (KeyCode::Down, _) | (KeyCode::Char('n'), true) => self.command_line.browse(false),
            // 補完。同じキーを続けて押すと候補を順に送る。
            (KeyCode::Tab, _) => {
                self.command_line
                    .complete(true, &self.vocabulary(), &cmdline::read_dir);
            }
            (KeyCode::BackTab, _) => {
                self.command_line
                    .complete(false, &self.vocabulary(), &cmdline::read_dir);
            }
            (KeyCode::Char(c), false) => self.command_line.push(c),
            _ => {}
        }
        DONE
    }

    /// `:` コマンドを1行実行する ([`Action::Ex`])。名前で [`EX_COMMANDS`] を引く。
    pub(super) fn execute(&mut self, line: &str) -> RunResult {
        let line = line.trim();
        let (name, argument) = match line.split_once(char::is_whitespace) {
            Some((name, rest)) => (name, Some(rest.trim()).filter(|a| !a.is_empty())),
            None => (line, None),
        };
        if name.is_empty() {
            return DONE;
        }
        let Some(command) = EX_COMMANDS.iter().find(|command| command.name == name) else {
            // 組み込みに無ければ設定ファイルで足したコマンド (M10)。
            return match self.user_command(name) {
                Some(function) => self.run_user_command(function, line, argument),
                None => Err(format!("unknown command: {name}").into()),
            };
        };
        let popup_before = self.popup.is_some();
        let result = (command.run)(self, argument)?;
        // 色選択の窓を開いただけの `:fill` は `.` の対象にしない。確定したときに
        // `:fill #rrggbb` として覚える。
        let opened_popup = self.popup.is_some() && !popup_before;
        if command.repeatable && !opened_popup {
            // 行ごと覚え、`.` で読み直す。`:move` などは変形として覚えた量を上書きするが、
            // 同じ行を読めば同じ量になる。
            self.remember_edit(Action::Ex(line.to_owned()));
        }
        Ok(result)
    }
}
