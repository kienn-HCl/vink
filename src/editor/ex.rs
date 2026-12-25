//! コマンドラインモード (§4.4) — `:` コマンドの登録表と、その処理。
//!
//! `:` コマンドは [`EX_COMMANDS`] の1行が名前・引数の種類・処理をまとめて持つ。
//! 実行も補完もこの表を引くので、表に無いコマンドは補完にも出ない。`:set` の設定も
//! 同じく [`VALUE_SETTINGS`] と [`Display::ALL`] から引く。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kurbo::{Point, Size};
use peniko::Color;

use super::popup::{PickerAction, StyleField, current_color, default_palette};
use super::{
    Action, CommandReturn, DONE, Editor, Error, ModeState, ObjectId, RunResult, TargetPolicy, info,
};
use crate::cmdline::{self, ArgKind, Vocabulary};
use crate::document::{
    Document, Image, LayerState, Node, ROOT, Reposition, Shape, Style, StylePatch, Text,
};
use crate::history::{Command as EditCommand, CommandKind, History};
use crate::image::ImageData;
use crate::input::key::{Key, KeyCode};
use crate::input::{Display, TransformAmount, TransformVerb};
use crate::svg;
use crate::text;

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

/// `:set` の値を取る設定 (`name=value`)。
struct ValueSetting {
    name: &'static str,
    set: fn(&mut Editor, &str) -> RunResult,
}

/// 値を取る設定の登録表。真偽の設定は [`Display::ALL`]。
///
/// 真偽の設定と名前が衝突しないよう、幅は `gridwidth` `strokewidth` と呼ぶ
/// (vim の `number` と `numberwidth` と同じ)。
const VALUE_SETTINGS: &[ValueSetting] = &[
    ValueSetting {
        name: "gridwidth",
        set: |editor, value| {
            let width = parse_positive(value).ok_or("gridwidth must be a positive number")?;
            editor.grid = width;
            // 新しい格子の交点へ吸着し直す。
            editor.cursor = editor.clamp_to_grid(editor.cursor);
            DONE
        },
    },
    // ペン。既にあるオブジェクトは変えない。それは `:fill` `:stroke` の役目 (§9)。
    ValueSetting {
        name: "fill",
        set: |editor, value| editor.set_pen_color(StyleField::Fill, value),
    },
    ValueSetting {
        name: "stroke",
        set: |editor, value| editor.set_pen_color(StyleField::Stroke, value),
    },
    ValueSetting {
        name: "strokewidth",
        set: |editor, value| {
            editor.default_style.stroke_width =
                parse_positive(value).ok_or("strokewidth must be a positive number")?;
            DONE
        },
    },
    // 文字のペン (M13)。フォントは同梱か OS にあるものだけを受け、表記は見つかった名前に揃える。
    ValueSetting {
        name: "font",
        set: |editor, value| {
            editor.text_font = text::find_family(value).ok_or_else(|| no_font(value))?;
            DONE
        },
    },
    ValueSetting {
        name: "fontsize",
        set: |editor, value| {
            editor.text_size = parse_positive(value).ok_or("fontsize must be a positive number")?;
            DONE
        },
    },
    // 下敷きの濃さ。0 で紙の色に埋もれ、1 で元の色のまま出る。見え方の設定なので履歴には積まない。
    ValueSetting {
        name: "backgroundopacity",
        set: |editor, value| {
            editor.background_opacity =
                parse_opacity(value).ok_or("backgroundopacity must be between 0 and 1")?;
            DONE
        },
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

/// 真偽の設定をどう変えるか (§4.4)。`opt` / `noopt` / `opt!` に対応する。
#[derive(Debug, Clone, Copy)]
pub(super) enum BoolOption {
    On,
    Off,
    Toggle,
}

impl BoolOption {
    fn apply(self, current: bool) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Toggle => !current,
        }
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

    /// `:w [file]` — 書き出す。`force` なら、別の既存ファイルも上書きする (§4.4)。
    fn write(&mut self, argument: Option<&str>, force: bool) -> RunResult {
        let path = match argument {
            Some(argument) => PathBuf::from(argument),
            None => self
                .document
                .file
                .clone()
                .ok_or("no file name: use :w <file.svg>")?,
        };
        if !force && self.is_other_existing_file(&path) {
            return Err("file exists: use :w! to overwrite".into());
        }
        svg::write_file(&self.document, &path)
            .map_err(|error| Error::from(format!("write failed: {error}")))?;
        let written = format!("written: {}", path.display());
        self.document.file = Some(path);
        self.history.mark_saved();
        info(written)
    }

    /// `path` が、いま開いているファイルとは別の、既にあるファイルか。
    ///
    /// 同じファイルかは文字列ではなく実体で比べる (`a.svg` と `./a.svg` は同じ)。
    /// 実体を比べられないときは別とみなす。
    fn is_other_existing_file(&self, path: &Path) -> bool {
        if !path.exists() {
            return false;
        }
        let Some(current) = &self.document.file else {
            return true;
        };
        match (std::fs::canonicalize(current), std::fs::canonicalize(path)) {
            (Ok(current), Ok(target)) => current != target,
            _ => true,
        }
    }

    /// `:wq [file]` / `:x` — 書き出せたら終了する。
    fn write_and_quit(&mut self, argument: Option<&str>, force: bool) -> RunResult {
        let result = self.write(argument, force)?;
        self.quit = true;
        Ok(result)
    }

    fn request_quit(&mut self, force: bool) -> RunResult {
        if !force && self.is_modified() {
            return Err("unsaved changes: use :wq to save, :q! to discard".into());
        }
        self.quit = true;
        DONE
    }

    /// `:set` — エディタの設定 (§4.4)。ペン (以後に描くもののスタイル) もここ。
    ///
    /// ドキュメントの編集ではないので履歴には積まない (vim の `:set` も undo できない)。
    fn set_option(&mut self, argument: Option<&str>) -> RunResult {
        const USAGE: &str = "usage: :set gridwidth=N | fill=[#RRGGBB|none] | stroke=[#RRGGBB|none] \
                             | strokewidth=N | font=NAME | fontsize=N | backgroundopacity=N \
                             | [no]grid[!] | [no]ruler[!] | [no]focus[!] | [no]backgroundvisible[!]";
        let argument = argument.ok_or(USAGE)?;
        if let Some((name, value)) = argument.split_once('=') {
            let name = name.trim();
            let setting = VALUE_SETTINGS
                .iter()
                .find(|setting| setting.name == name)
                .ok_or_else(|| Error::from(format!("unknown option: {name}")))?;
            return (setting.set)(self, value.trim());
        }
        // 真偽の設定。`opt` / `noopt` / `opt!` の3つの形を受ける (vim と同じ)。
        let (name, action) = match argument.strip_suffix('!') {
            Some(name) => (name, BoolOption::Toggle),
            None => match argument.strip_prefix("no") {
                Some(name) => (name, BoolOption::Off),
                None => (argument, BoolOption::On),
            },
        };
        let display = Display::ALL
            .into_iter()
            .find(|display| display.name() == name)
            .ok_or_else(|| Error::from(format!("unknown option: {argument}")))?;
        self.set_display(display, action);
        DONE
    }

    /// 表示の切り替え (§6)。`:set grid` 系と `zr` `zg` の両方がここを通る。
    pub(super) fn set_display(&mut self, display: Display, action: BoolOption) {
        let flag = match display {
            Display::Grid => &mut self.show_grid,
            Display::Ruler => &mut self.relative_ruler,
            Display::Focus => &mut self.focus,
            Display::BackgroundVisible => &mut self.show_background,
        };
        *flag = action.apply(*flag);
    }

    /// `:e file.svg` — SVG を読み込む (§4.4)。
    ///
    /// 読み込みは元のドキュメントを丸ごと置き換えるので、履歴も畳んで作り直す。
    /// 未保存の変更があるときは `:e!` でないと通さない (`:q` と同じ扱い)。
    fn edit_file(&mut self, argument: Option<&str>, force: bool) -> RunResult {
        let path = PathBuf::from(argument.ok_or("usage: :e <file.svg>")?);
        if !force && self.is_modified() {
            return Err("unsaved changes: use :e! to discard".into());
        }
        let read =
            svg::read_file(&path).map_err(|error| Error::from(format!("read failed: {error}")))?;
        let count = read.document.leaf_count();
        let skipped = read.skipped;
        self.reset_document(read.document);
        let message = if skipped > 0 {
            format!(
                "read {}: {count} object(s), {skipped} element(s) skipped",
                path.display()
            )
        } else {
            format!("read {}: {count} object(s)", path.display())
        };
        self.document.file = Some(path);
        info(message)
    }

    /// `:image file` — 画像を読み、左上をカーソルに合わせて今のレイヤーの一番上へ置く (M12)。
    ///
    /// 1 画素をキャンバスの 1 単位にした大きさで置く。大きさは置いたあとで `s` や `:scale` で
    /// 変える。置くのは1回の undo で戻る。
    fn insert_image(&mut self, argument: Option<&str>) -> RunResult {
        let path = PathBuf::from(argument.ok_or("usage: :image <file.png|file.jpg>")?);
        self.ensure_layer_editable(self.document.active_layer())?;
        let data = ImageData::read_file(&path)
            .map_err(|error| Error::from(format!("can't read {}: {error}", path.display())))?;
        let size = data.size();
        let shape = Shape::Image(Image::at(self.cursor, Arc::new(data)));
        let object = self.document.new_object(shape, Style::default());
        let placements = self.document.append_placements(vec![Node::Object(object)]);
        self.history.push(
            EditCommand::new(CommandKind::Insert(placements)),
            &mut self.document,
        );
        self.consume_selection();
        info(format!(
            "image: {} ({}x{})",
            path.display(),
            size.width,
            size.height
        ))
    }

    /// `:text 文字列` — カーソルの位置に文字を置く (M13)。
    ///
    /// フォントと大きさは文字のペン (`:set font=` `:set fontsize=`)。色はペンの塗りで、塗りが
    /// 無ければ線の色を塗りに回す。文字は塗りで読むもので、線のペンのまま縁取りにすると細い線で
    /// 字の輪郭だけが出て読みにくいため。線は付けない (`:stroke` で後から付けられる)。
    fn insert_text(&mut self, argument: Option<&str>) -> RunResult {
        let content = argument.ok_or("usage: :text <string>")?;
        self.ensure_layer_editable(self.document.active_layer())?;
        self.place_text(self.cursor, content.to_owned());
        self.consume_selection();
        DONE
    }

    /// `:font 名前` — 対象の文字のフォント (M13)。
    fn set_font(&mut self, argument: Option<&str>) -> RunResult {
        let argument = argument.ok_or("usage: :font <family>")?;
        let family = text::find_family(argument).ok_or_else(|| no_font(argument))?;
        self.retext(|text| text.family = family.clone())
    }

    /// `:fontsize N` — 対象の文字の大きさ (M13)。
    fn set_font_size(&mut self, argument: Option<&str>) -> RunResult {
        let argument = argument.ok_or("usage: :fontsize N")?;
        let size = parse_positive(argument).ok_or("fontsize must be a positive number")?;
        self.retext(|text| text.size = size)
    }

    /// 対象のうち文字のものを書き換える。`restyle` の文字版。
    ///
    /// 対象に文字が1つも無ければエラー。文字以外は黙って飛ばす (グループを指せば中の文字だけに効く)。
    fn retext(&mut self, change: impl Fn(&mut Text)) -> RunResult {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        let targets = self.document.outermost(&targets);
        let before: Vec<Node> = targets
            .iter()
            .filter_map(|&id| self.document.node(id).cloned())
            .collect();
        let mut found = false;
        let mut changed = false;
        let after: Vec<Node> = before
            .iter()
            .map(|node| {
                let mut node = node.clone();
                node.for_each_object(&mut |object| {
                    if let Shape::Text(text) = &mut object.shape {
                        found = true;
                        let old = text.clone();
                        change(text);
                        changed |= *text != old;
                    }
                });
                node
            })
            .collect();
        if !found {
            return Err("no text in the target".into());
        }
        self.consume_selection();
        if !changed {
            return DONE;
        }
        self.history.push(
            EditCommand::new(CommandKind::Replace { before, after }),
            &mut self.document,
        );
        DONE
    }

    /// `:background [file]` — トレース用の下敷きを敷く (M12)。
    ///
    /// 縦横比を保ってキャンバスに収まる最大の大きさにし、中央に置く。写真を写すのが用途なので、
    /// 置いてから合わせる手間を省く。すでに下敷きがあれば差し替える。引数が無ければ今の下敷きの
    /// 大きさを知らせる。
    fn set_background(&mut self, argument: Option<&str>) -> RunResult {
        let Some(argument) = argument else {
            let image = self.document.background.as_ref().ok_or("no background")?;
            let size = image.data.size();
            return info(format!("background: {}x{}", size.width, size.height));
        };
        let path = PathBuf::from(argument);
        let data = ImageData::read_file(&path)
            .map_err(|error| Error::from(format!("can't read {}: {error}", path.display())))?;
        let size = data.size();
        let image = Image {
            affine: fit_into(size, self.document.canvas),
            data: Arc::new(data),
        };
        self.history.push(
            EditCommand::new(CommandKind::Background {
                before: self.document.background.clone(),
                after: Some(image),
            }),
            &mut self.document,
        );
        info(format!(
            "background: {} ({}x{})",
            path.display(),
            size.width,
            size.height
        ))
    }

    /// `:nobackground` — 下敷きを外す (M12)。`u` で戻る。
    fn remove_background(&mut self) -> RunResult {
        let before = self.document.background.clone().ok_or("no background")?;
        self.history.push(
            EditCommand::new(CommandKind::Background {
                before: Some(before),
                after: None,
            }),
            &mut self.document,
        );
        DONE
    }

    /// `:enew` — 白紙から始める (§4.4)。
    fn new_document(&mut self, force: bool) -> RunResult {
        if !force && self.is_modified() {
            return Err("unsaved changes: use :enew! to discard".into());
        }
        self.reset_document(Document::default());
        DONE
    }

    /// ドキュメントを差し替え、それに紐づく状態を初期化する。
    ///
    /// 履歴・選択・レジスタは古いドキュメントのオブジェクトを指しているので、
    /// 持ち越すと存在しない ID を触ることになる。
    fn reset_document(&mut self, document: Document) {
        self.document = document;
        self.history = History::default();
        self.last_selection.clear();
        self.register = None;
        self.last_edit = None;
        self.state = ModeState::Normal;
        self.pending = None;
        self.popup = None;
        self.cursor = self.clamp_to_grid(Point::new(
            self.document.canvas.width / 2.0,
            self.document.canvas.height / 2.0,
        ));
    }

    /// `:fill #RRGGBB` / `:fill none` — 対象の塗り (§4.4)。引数を省くと色選択を開く。
    fn set_fill(&mut self, argument: Option<&str>) -> RunResult {
        let Some(argument) = argument else {
            return self.open_style_picker(StyleField::Fill);
        };
        let fill = parse_paint(argument).ok_or_else(|| bad_color(argument))?;
        self.restyle(StylePatch {
            fill: Some(fill),
            ..StylePatch::default()
        })
    }

    /// `:stroke #RRGGBB [width]` / `:stroke none` — 対象の線 (§4.4)。引数を省くと色選択を開く。
    fn set_stroke(&mut self, argument: Option<&str>) -> RunResult {
        let Some(argument) = argument else {
            return self.open_style_picker(StyleField::Stroke);
        };
        let mut parts = argument.split_whitespace();
        let color = parts
            .next()
            .and_then(parse_paint)
            .ok_or_else(|| bad_color(argument))?;
        let width = match parts.next() {
            Some(text) => Some(
                parse_positive(text).ok_or_else(|| Error::from(format!("bad width: {text}")))?,
            ),
            None => None,
        };
        self.restyle(StylePatch {
            stroke: Some(color),
            stroke_width: width,
            ..StylePatch::default()
        })
    }

    /// `:fill` / `:stroke` の引数を省いたときの色選択 (§4.5)。
    ///
    /// 暗黙の対象が無ければ窓を開かずにエラー。コマンドラインから開いたときは、
    /// 取り消しでビジュアルへ戻れるよう、先に入る前のモードへ抜けておく。
    fn open_style_picker(&mut self, field: StyleField) -> RunResult {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        if self.popup.is_some() {
            return Err("a popup is already open".into());
        }
        let current = current_color(&self.document, &targets, field);
        self.leave_command_line();
        self.open_picker(PickerAction::Style(field), default_palette(), current)?;
        DONE
    }

    /// `:set fill=` / `:set stroke=` — ペンの色 (§4.4)。値を省くと色選択を開く (§4.5)。
    fn set_pen_color(&mut self, field: StyleField, value: &str) -> RunResult {
        if value.trim().is_empty() {
            if self.popup.is_some() {
                return Err("a popup is already open".into());
            }
            let current = field.get(&self.default_style);
            self.leave_command_line();
            self.open_picker(PickerAction::Pen(field), default_palette(), current)?;
            return DONE;
        }
        let paint = parse_paint(value).ok_or_else(|| bad_color(value))?;
        field.set(&mut self.default_style, paint);
        DONE
    }

    /// スタイルの変更を暗黙の対象 (§3.2) へ適用する。
    ///
    /// 対象ごとに、指定した属性だけを変える。対象が無ければエラー。ペンには
    /// 落ちない — 描いた直後はカーソルが図形の上にあるので、ペンのつもりで
    /// 描いたばかりの図形を塗り替えてしまう (§9)。ペンは `:set` で変える。
    fn restyle(&mut self, patch: StylePatch) -> RunResult {
        let targets = self.resolve(TargetPolicy::Implicit)?;
        // グループを指していれば、中のオブジェクトすべてに当てる。
        let targets = self.document.outermost(&targets);
        let before: Vec<Node> = targets
            .iter()
            .filter_map(|&id| self.document.node(id).cloned())
            .collect();
        let mut changed = false;
        let after: Vec<Node> = before
            .iter()
            .map(|node| {
                let mut node = node.clone();
                node.for_each_object(&mut |object| {
                    let style = patch.apply(object.style);
                    changed |= style != object.style;
                    object.style = style;
                });
                node
            })
            .collect();
        self.consume_selection();
        // 何も変わらないなら履歴に積まない。積むと未保存扱いになる (§9)。
        if !changed {
            return DONE;
        }
        self.history.push(
            EditCommand::new(CommandKind::Replace { before, after }),
            &mut self.document,
        );
        DONE
    }

    /// `:resize WxH` — キャンバスサイズ (§4.4)。ドキュメントの編集なので履歴に積む。
    /// `:layer [N|name]` — レイヤーの一覧と、今のレイヤーの切り替え (§4.4)。
    ///
    /// 引数が無ければ一覧をステータスラインに出す。番号は下から 1 始まりで、今のレイヤーに
    /// `*` を付ける。長ければ今のレイヤーのまわりだけを出す。引数が数字なら番号、それ以外は
    /// 名前で選ぶ。切り替えはドキュメントの中身を変えないので履歴に積まない (`:set` と同じ)。
    fn layer(&mut self, argument: Option<&str>) -> RunResult {
        let Some(argument) = argument else {
            let layers = self.layer_names();
            return info(layer_list(&layers, self.document.active_layer()));
        };
        let (id, name) = self.find_layer(argument)?;
        self.document.set_active_layer(id);
        let state = self.document.layer_state(id);
        let mark = state.map(|state| layer_marks(&state)).unwrap_or_default();
        info(format!("layer: {name}{mark}"))
    }

    /// レイヤーの ID と、表示に使う名前・印 (`(hidden)` `(locked)`) を下から順に。
    fn layer_names(&self) -> Vec<(ObjectId, String)> {
        self.document
            .layers()
            .enumerate()
            .map(|(i, layer)| {
                let name = layer.name.clone().unwrap_or_else(|| format!("layer{i}"));
                let state = LayerState {
                    name: None,
                    hidden: layer.hidden,
                    locked: layer.locked,
                };
                (layer.id, format!("{name}{}", layer_marks(&state)))
            })
            .collect()
    }

    /// 番号 (下から 1 始まり) か名前でレイヤーを探す。見つからなければエラー。
    fn find_layer(&self, argument: &str) -> Result<(ObjectId, String), Error> {
        let argument = argument.trim();
        let layers: Vec<(ObjectId, String)> = self
            .document
            .layers()
            .enumerate()
            .map(|(i, layer)| {
                let name = layer.name.clone().unwrap_or_else(|| format!("layer{i}"));
                (layer.id, name)
            })
            .collect();
        let chosen = match argument.parse::<usize>() {
            Ok(number) => number.checked_sub(1).and_then(|i| layers.get(i)),
            Err(_) => layers.iter().find(|(_, name)| name == argument),
        };
        chosen
            .cloned()
            .ok_or_else(|| Error::from(format!("no such layer: {argument}")))
    }

    /// 引数があればそのレイヤー、無ければ今のレイヤー。
    fn layer_or_active(&self, argument: Option<&str>) -> Result<(ObjectId, String), Error> {
        match argument {
            Some(argument) => self.find_layer(argument),
            None => {
                let active = self.document.active_layer();
                let index = self
                    .document
                    .layers()
                    .position(|layer| layer.id == active)
                    .unwrap_or(0);
                self.find_layer(&(index + 1).to_string())
            }
        }
    }

    /// `:tolayer N|name` — 暗黙の対象 (§3.2) を別のレイヤーのいちばん上へ移す (§4.4)。
    ///
    /// 画面で見た位置のまま移す (祖先の変換を焼き込み、行き先のレイヤーの内側へ移し直す)。
    /// 移したものどうしの前後関係は保つ。すでに行き先のレイヤーに入っているものは動かさない。
    /// 抜いたせいで空になったグループは `d` と同じく消える。
    fn move_to_layer(&mut self, argument: Option<&str>) -> RunResult {
        let argument = argument.ok_or("usage: :tolayer N | :tolayer name")?;
        let (layer, name) = self.find_layer(argument)?;
        self.ensure_layer_editable(layer)?;
        let targets = self.resolve(TargetPolicy::Implicit)?;
        let members: Vec<ObjectId> = self
            .document
            .outermost(&targets)
            .into_iter()
            .filter(|&id| self.document.layer_of(id) != Some(layer))
            .collect();
        self.consume_selection();
        if members.is_empty() {
            return info(format!("already on layer {name}"));
        }
        let nodes: Vec<Node> = members
            .iter()
            .filter_map(|&id| self.document.canvas_node(id))
            .collect();
        let removals = self.document.placements_for_delete(&members);
        let inserts = self.document.append_placements_to(layer, nodes);
        let count = members.len();
        self.history.push(
            EditCommand::new(CommandKind::Group(vec![
                EditCommand::new(CommandKind::Delete(removals)),
                EditCommand::new(CommandKind::Insert(inserts)),
            ])),
            &mut self.document,
        );
        let noun = if count == 1 { "object" } else { "objects" };
        info(format!("{count} {noun} moved to layer {name}"))
    }

    /// `:layermove N` / `:layermove +N` / `:layermove -N` — 今のレイヤーを N 番目 (下から
    /// 1 始まり) へ、または N 枚ぶん上 / 下へ動かす (§4.4)。端を越えたら端で止まる。
    fn reorder_layer(&mut self, argument: Option<&str>) -> RunResult {
        let argument = argument
            .map(str::trim)
            .ok_or("usage: :layermove N | :layermove +N | :layermove -N")?;
        let bad = || Error::from(format!("bad argument: {argument}"));
        let active = self.document.active_layer();
        let count = self.document.layers().count();
        let from = self
            .document
            .layers()
            .position(|layer| layer.id == active)
            .ok_or("no layer")?;
        let to = if let Some(up) = argument.strip_prefix('+') {
            from.saturating_add(up.parse::<usize>().map_err(|_| bad())?)
        } else if let Some(down) = argument.strip_prefix('-') {
            from.saturating_sub(down.parse::<usize>().map_err(|_| bad())?)
        } else {
            argument
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .ok_or_else(bad)?
        }
        .min(count - 1);
        if to == from {
            return info("layer not moved");
        }
        self.history.push(
            EditCommand::new(CommandKind::Reorder(vec![Reposition {
                id: active,
                parent: ROOT,
                from,
                to,
            }])),
            &mut self.document,
        );
        // 並べ替えで取り出して差し戻すと、そのたびに今のレイヤーが動いたレイヤーになる。
        self.document.set_active_layer(active);
        info(format!("layer moved to {}", to + 1))
    }

    /// `:layername 名前` — 今のレイヤーの名前を変える (§4.4)。
    ///
    /// 名前は SVG の `id` になり、`:layer 名前` でも引くので、ほかのレイヤーと同じ名前、
    /// 数字だけの名前 (`:layer 2` と区別できない)、空白を含む名前は受けない。
    fn rename_layer(&mut self, argument: Option<&str>) -> RunResult {
        let name = argument
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or("usage: :layername name")?;
        if name.chars().any(char::is_whitespace) {
            return Err("layer name must not contain spaces".into());
        }
        if name.chars().all(|c| c.is_ascii_digit()) {
            return Err("layer name must not be a number".into());
        }
        let active = self.document.active_layer();
        if self
            .document
            .layers()
            .any(|layer| layer.id != active && layer.name.as_deref() == Some(name))
        {
            return Err(format!("layer name already used: {name}").into());
        }
        let before = self.document.layer_state(active).ok_or("no layer")?;
        if before.name.as_deref() == Some(name) {
            return DONE;
        }
        let after = LayerState {
            name: Some(name.to_owned()),
            ..before.clone()
        };
        self.history.push(
            EditCommand::new(CommandKind::Layer {
                id: active,
                before,
                after,
            }),
            &mut self.document,
        );
        info(format!("layer: {name}"))
    }

    /// `:layerdelete [N|name]` — レイヤーを中身ごと消す (§4.4)。最後の1枚は消せない。
    ///
    /// 今のレイヤーを消したら、その下のレイヤーが今のレイヤーになる (`o` の undo と同じ)。
    fn delete_layer(&mut self, argument: Option<&str>) -> RunResult {
        let (id, name) = self.layer_or_active(argument)?;
        if self.document.layers().count() <= 1 {
            return Err("cannot delete the last layer".into());
        }
        let active = self.document.active_layer();
        let placements = self.document.placements_for_delete(&[id]);
        self.history.push(
            EditCommand::new(CommandKind::Delete(placements)),
            &mut self.document,
        );
        // 今のレイヤー以外を消したなら、今のレイヤーはそのまま。
        if id != active {
            self.document.set_active_layer(active);
        }
        info(format!("layer deleted: {name}"))
    }

    /// `:layerhide` `:layershow` `:layerlock` `:layerunlock` `[N|name]` — レイヤーの表示と
    /// ロックを切り替える (§4.4)。引数が無ければ今のレイヤー。保存する SVG が変わるので履歴に積む。
    fn change_layer_flag(
        &mut self,
        argument: Option<&str>,
        flag: LayerFlag,
        on: bool,
    ) -> RunResult {
        let (id, name) = self.layer_or_active(argument)?;
        let before = self.document.layer_state(id).ok_or("no layer")?;
        let mut after = before.clone();
        match flag {
            LayerFlag::Hidden => after.hidden = on,
            LayerFlag::Locked => after.locked = on,
        }
        if after == before {
            return info(format!("layer {name} is already {}", flag.word(on)));
        }
        self.history.push(
            EditCommand::new(CommandKind::Layer { id, before, after }),
            &mut self.document,
        );
        info(format!("layer {name}: {}", flag.word(on)))
    }

    /// 描いたり貼ったりする先のレイヤーが隠れているかロックされていればエラー (§4.4)。
    pub(super) fn ensure_layer_editable(&self, layer: ObjectId) -> RunResult {
        let Some(state) = self.document.layer_state(layer) else {
            return DONE;
        };
        let name = state.name.clone().unwrap_or_default();
        if state.hidden {
            return Err(format!("layer is hidden: {name}").into());
        }
        if state.locked {
            return Err(format!("layer is locked: {name}").into());
        }
        DONE
    }

    fn resize_canvas(&mut self, argument: Option<&str>) -> RunResult {
        let size = argument
            .and_then(|a| a.split_once(['x', 'X']))
            .and_then(
                |(width, height)| match (width.trim().parse(), height.trim().parse()) {
                    (Ok(width), Ok(height)) => Some(Size::new(width, height)),
                    _ => None,
                },
            )
            .filter(|s: &Size| s.width > 0.0 && s.height > 0.0)
            .ok_or("usage: :resize WxH")?;
        self.history.push(
            EditCommand::new(CommandKind::Resize {
                from: self.document.canvas,
                to: size,
            }),
            &mut self.document,
        );
        self.cursor = self.clamp_to_grid(self.cursor);
        DONE
    }

    /// `:move X Y` `:scale N[%]` `:rotate N` — 数値指定の変形 (§4.4)。
    ///
    /// 引数を量に読み替えて [`Action::TransformBy`] として実行する。対話版と違って
    /// 即座に確定する。引数を先に読むので、読めなければ対象を掴まず、選択も残る。
    fn command_transform(&mut self, verb: TransformVerb, argument: Option<&str>) -> RunResult {
        let argument = argument.ok_or("missing amount")?;
        let bad = || Error::from(format!("bad argument: {argument}"));
        let mut amount = TransformAmount::default();
        match verb {
            TransformVerb::Move => {
                let (x, y) = parse_pair(argument).ok_or_else(bad)?;
                amount.delta = kurbo::Vec2::new(x, y);
            }
            TransformVerb::Scale | TransformVerb::ScaleAtCenter => {
                // 0 だけは図形を潰すので受け付けない。負は鏡映として受け付ける (§9)。
                let percent: f64 = argument
                    .trim_end_matches('%')
                    .trim()
                    .parse()
                    .map_err(|_| bad())?;
                if !percent.is_finite() {
                    return Err(bad());
                }
                if percent == 0.0 {
                    return Err("scale must not be 0".into());
                }
                amount.scale = kurbo::Vec2::new(percent / 100.0, percent / 100.0);
            }
            TransformVerb::Rotate | TransformVerb::RotateAtCenter => {
                amount.angle = argument.trim().parse().map_err(|_| bad())?;
            }
        }
        self.run(Action::TransformBy { verb, amount })
    }
}

fn bad_color(text: &str) -> Error {
    Error::from(format!("bad color: {}", text.trim()))
}

/// 見つからないフォントのエラー。
fn no_font(name: &str) -> Error {
    Error::from(format!("no such font: {name}"))
}

fn parse_positive(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| *v > 0.0)
}

/// 下敷きの濃さ (0〜1) を読む。`NaN` は範囲の比較が偽になるので弾かれる。
fn parse_opacity(text: &str) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| (0.0..=1.0).contains(v))
}

/// 塗りや線の指定を読む。`#RRGGBB` か、`none` で「無し」(§4.4)。読めなければ `None`。
fn parse_paint(text: &str) -> Option<Option<Color>> {
    match text.trim() {
        "none" => Some(None),
        color => parse_color(color).map(Some),
    }
}

/// `#RRGGBB` を読む (§4.4)。
pub(super) fn parse_color(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some(Color::from_rgb8(byte(0)?, byte(2)?, byte(4)?))
}

/// `:move X Y` の引数を読む。空白かカンマで区切る。
fn parse_pair(text: &str) -> Option<(f64, f64)> {
    let mut parts = text
        .split([' ', ',', '\t'])
        .filter(|part| !part.is_empty())
        .map(str::parse::<f64>);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(x)), Some(Ok(y)), None) => Some((x, y)),
        _ => None,
    }
}

/// `:layerhide` などが切り替えるレイヤーの属性。
#[derive(Debug, Clone, Copy)]
pub enum LayerFlag {
    Hidden,
    Locked,
}

impl LayerFlag {
    fn word(self, on: bool) -> &'static str {
        match (self, on) {
            (Self::Hidden, true) => "hidden",
            (Self::Hidden, false) => "shown",
            (Self::Locked, true) => "locked",
            (Self::Locked, false) => "unlocked",
        }
    }
}

/// レイヤーの名前の後ろに付ける印。`(hidden)` `(locked)` `(hidden, locked)`。
pub(super) fn layer_marks(state: &LayerState) -> String {
    match (state.hidden, state.locked) {
        (false, false) => String::new(),
        (true, false) => " (hidden)".to_owned(),
        (false, true) => " (locked)".to_owned(),
        (true, true) => " (hidden, locked)".to_owned(),
    }
}

/// `:layer` の一覧。`1 layer0  *2 sky` のように並べる。ステータスラインに収まるよう、
/// 長ければ今のレイヤーのまわりだけを残して端を `...` にする。
fn layer_list(layers: &[(ObjectId, String)], active: ObjectId) -> String {
    const WIDTH: usize = 64;
    let items: Vec<String> = layers
        .iter()
        .enumerate()
        .map(|(i, (id, name))| {
            let mark = if *id == active { "*" } else { "" };
            format!("{mark}{} {name}", i + 1)
        })
        .collect();
    let at = layers.iter().position(|(id, _)| *id == active).unwrap_or(0);
    // 今のレイヤーから外へ、収まるだけ広げる。
    let (mut from, mut to) = (at, at + 1);
    let width = |from: usize, to: usize| items[from..to].iter().map(|s| s.len() + 2).sum::<usize>();
    loop {
        let grew_up = to < items.len() && width(from, to + 1) <= WIDTH;
        if grew_up {
            to += 1;
        }
        let grew_down = from > 0 && width(from - 1, to) <= WIDTH;
        if grew_down {
            from -= 1;
        }
        if !grew_up && !grew_down {
            break;
        }
    }
    let mut text = String::from("layers: ");
    if from > 0 {
        text.push_str("...  ");
    }
    text.push_str(&items[from..to].join("  "));
    if to < items.len() {
        text.push_str("  ...");
    }
    text
}

/// 画素で `size` の画像を、縦横比を保ったまま `canvas` に収まる最大の大きさにして中央に置く変換。
fn fit_into(size: Size, canvas: Size) -> kurbo::Affine {
    let scale = (canvas.width / size.width).min(canvas.height / size.height);
    let offset = kurbo::Vec2::new(
        (canvas.width - size.width * scale) / 2.0,
        (canvas.height - size.height * scale) / 2.0,
    );
    kurbo::Affine::translate(offset) * kurbo::Affine::scale(scale)
}
