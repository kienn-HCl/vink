//! 設定と拡張 (M10 の素振り — mlua / Lua 5.4)。
//!
//! 設定ファイル (`init.lua`) を読み、スクリプトに次の3つを開く。
//!
//! - `vink.map(mode, lhs, rhs)` — キー割り当て。`rhs` は `:` コマンド1行
//!   (`Bind::Action(Action::Ex(..))` になる)。`mode` は `"n"` `"v"` `"d"` か、その並び
//! - `vink.command(name, function(args) ... end)` — ユーザー定義の `:` コマンド。
//!   名前は大文字で始める (vim と同じ。組み込みと衝突しない)
//! - `vink.ex(line)` — `:` コマンドを1行実行する。[`Editor::run`] を通るので、打鍵から
//!   実行したのと同じになる。失敗すれば Lua のエラーになる
//!
//! ## `&mut Editor` の渡し方
//!
//! Lua の状態はエディタが持つ ([`Script`])。スクリプトを動かすあいだだけ `Lua::scope` で
//! `&mut Editor` を借りた関数 (ホスト関数) を作り、`host.call` に差す。Lua 側の `vink.*` は
//! 前置き ([`PRELUDE`]) で作った普通の Lua 関数で、`host.call` を経由して呼ぶ。スコープの
//! 外 (ホスト関数が無いとき) に呼ばれたらエラーにする。
//!
//! 入れ子 (ユーザーコマンドが `vink.ex` で別のユーザーコマンドを呼ぶ) では、内側の
//! スコープが新しいホスト関数を差し、抜けるときに前のものへ戻す。Rust から見ると、
//! 外側のホスト関数が持つ `&mut Editor` を内側へ貸し直しているだけなので `unsafe` は要らない。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mlua::{Function, HookTriggers, Lua, LuaOptions, MultiValue, StdLib, Table, Value, VmState};

use super::{Action, DONE, Editor, Error, ModeState, RunResult};
use crate::cmdline::{ArgKind, Vocabulary};
use crate::input::key::KeyParseError;
use crate::input::keymap::{Bind, Keymap, KeymapError};
use crate::mode::Mode;

/// スクリプトの呼び出しの入れ子の上限。自分を呼ぶユーザーコマンドを止める。
const MAX_DEPTH: u32 = 50;

/// 1回の呼び出し (設定ファイルの読み込み、ユーザーコマンド1回) に使ってよい時間。
/// `while true do end` で固まらないようにする。
const TIME_LIMIT: Duration = Duration::from_secs(2);

/// スクリプトが使ってよいメモリ。`string.rep("x", 1e10)` で落ちないようにする。
const MEMORY_LIMIT: usize = 64 << 20;

/// 時間切れを何命令ごとに見るか。
const HOOK_INTERVAL: u32 = 100_000;

/// `vink` テーブルを作る前置き。`host.call` はスクリプトを動かすあいだだけ差される。
///
/// ホスト関数は `(true, 値)` か `(false, 理由)` を返し、ここで Lua のエラーへ直す。
/// Rust 側で直接エラーを投げると呼び出し位置 (`init.lua:3:`) が付かないため、
/// `error(..., 2)` で呼んだ行を指させる。
const PRELUDE: &str = r#"
local host = ...
local function api(name)
  return function(...)
    local call = host.call
    if call == nil then
      error("vink." .. name .. " is only available while vink runs a script", 2)
    end
    local ok, result = call(name, ...)
    if not ok then
      error("vink." .. name .. ": " .. result, 2)
    end
    return result
  end
end
vink = { map = api("map"), command = api("command"), ex = api("ex") }
"#;

/// Lua の状態と、スクリプトが足したもの。
pub(super) struct Script {
    lua: Lua,
    /// 前置きが `vink.*` の呼び先として見るテーブル。
    host: Table,
    /// ユーザー定義の `:` コマンド。名前の順に並ぶので、補完にそのまま出せる。
    commands: BTreeMap<String, Function>,
}

/// 今の呼び出しの締め切り。フックが見る。
struct Deadline(Instant);

impl Script {
    fn new() -> mlua::Result<Self> {
        // io・os・package・debug は入れない。ファイルや OS に触れるのはエディタの
        // `:` コマンド (`:w` `:e`) を通したときだけにする。
        let libs = StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH;
        let lua = Lua::new_with(libs, LuaOptions::default())?;
        // 基本ライブラリのうちファイルを読むもの。`load` (文字列から) は残す。
        let globals = lua.globals();
        for name in ["dofile", "loadfile"] {
            globals.raw_set(name, Value::Nil)?;
        }
        lua.set_memory_limit(MEMORY_LIMIT)?;
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(HOOK_INTERVAL),
            |lua, _| match lua.app_data_ref::<Deadline>() {
                Some(deadline) if Instant::now() > deadline.0 => Err(mlua::Error::runtime(
                    format!("script took longer than {}s", TIME_LIMIT.as_secs()),
                )),
                _ => Ok(VmState::Continue),
            },
        )?;
        let host = lua.create_table()?;
        lua.load(PRELUDE)
            .set_name("=prelude")
            .call::<()>(host.clone())?;
        Ok(Self {
            lua,
            host,
            commands: BTreeMap::new(),
        })
    }
}

/// 設定ファイルの場所。`VINK_CONFIG` があればそれ。
///
/// Linux などは `$XDG_CONFIG_HOME/vink/init.lua` (無ければ `~/.config/vink/init.lua`)、
/// Windows は `%APPDATA%\vink\init.lua`。
pub fn config_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("VINK_CONFIG") {
        return Some(PathBuf::from(path));
    }
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    Some(base?.join("vink").join("init.lua"))
}

impl Editor {
    /// 起動時に設定ファイルを読む。ファイルが無ければ何もしない (Lua の状態も作らない)。
    ///
    /// 失敗しても起動は止めず、ステータスラインに出す。
    pub fn load_startup_config(&mut self) {
        let Some(path) = config_path().filter(|path| path.is_file()) else {
            return;
        };
        let result = self.source_file(&path, true);
        self.show(result);
    }

    /// `:source [file]` (§4.4)。
    ///
    /// 引数が無ければ設定ファイルを最初から読み直す。キーマップを既定へ戻し、ユーザー
    /// コマンドも Lua の状態も捨ててから読むので、ファイルから消した行は残らない。
    /// 引数があれば、そのファイルを今の状態に足して読む (vim の `:source` と同じ)。
    pub(super) fn source(&mut self, argument: Option<&str>) -> RunResult {
        match argument {
            Some(file) => self.source_file(Path::new(file), false),
            None => {
                if self.script_depth > 0 {
                    return Err("cannot reload the config from a script".into());
                }
                let path = config_path().ok_or("no config path: set VINK_CONFIG")?;
                self.source_file(&path, true)
            }
        }
    }

    fn source_file(&mut self, path: &Path, fresh: bool) -> RunResult {
        let source = std::fs::read_to_string(path)
            .map_err(|error| Error::from(format!("cannot read {}: {error}", path.display())))?;
        // エラーの位置は `init.lua:3:` のようにファイル名だけで出す。ステータスラインは狭い。
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        self.run_config(&source, &name, fresh)
    }

    /// 設定を読む。`fresh` なら、キーマップとスクリプトの状態を作り直してから読む。
    fn run_config(&mut self, source: &str, name: &str, fresh: bool) -> RunResult {
        if fresh {
            *self.parser.keymap_mut() = Keymap::default();
            self.script = None;
        }
        if self.script.is_none() {
            self.script = Some(Script::new().map_err(script_error)?);
        }
        self.with_host(|lua| lua.load(source).set_name(format!("@{name}")).exec())
            .map_err(script_error)?;
        DONE
    }

    /// 補完の材料。組み込みの登録表に、スクリプトが足したコマンドを加える。
    pub(super) fn vocabulary(&self) -> Vocabulary {
        let mut vocabulary = super::ex::vocabulary();
        if let Some(script) = &self.script {
            vocabulary.commands.extend(
                script
                    .commands
                    .keys()
                    .map(|name| (name.clone(), ArgKind::Value)),
            );
            vocabulary.commands.sort_by(|a, b| a.0.cmp(&b.0));
        }
        vocabulary
    }

    /// ユーザー定義の `:` コマンドを名前で引く。
    pub(super) fn user_command(&self, name: &str) -> Option<Function> {
        self.script.as_ref()?.commands.get(name).cloned()
    }

    /// ユーザー定義の `:` コマンドを実行する。関数には引数の文字列 (無ければ `nil`) を渡す。
    ///
    /// 関数が文字列を返せば知らせとして出し、エラーを投げればエラーとして出す。
    pub(super) fn run_user_command(
        &mut self,
        function: Function,
        line: &str,
        argument: Option<&str>,
    ) -> RunResult {
        let previous_edit = self.last_edit.take();
        let result = self.with_host(|_| function.call::<Value>(argument));
        // 中で `.` の対象になる編集をしたなら、行ごと覚える。`.` で `:Accent` 全体を
        // 繰り返すため。何も編集しなかったなら、前に覚えていたものへ戻す。
        // `.` の再生中は `remember_edit` が何もしないので、前のもの (= この行) へ戻る。
        match (&result, self.last_edit.is_some()) {
            (Ok(_), true) => self.last_edit = Some(Action::Ex(line.to_owned())),
            (_, false) => self.last_edit = previous_edit,
            (Err(_), true) => {}
        }
        let value = result.map_err(script_error)?;
        // 中の `vink.ex` は選択を保ったまま実行してある。ここで消費する (§4.3)。
        self.consume_selection();
        Ok(match value {
            Value::String(text) => Some(text.to_string_lossy()),
            _ => None,
        })
    }

    /// スクリプトを動かす。そのあいだだけ `vink.*` の呼び先 (ホスト関数) を差す。
    fn with_host<R>(&mut self, body: impl FnOnce(&Lua) -> mlua::Result<R>) -> mlua::Result<R> {
        let Some(script) = &self.script else {
            return Err(mlua::Error::runtime("no script state"));
        };
        if self.script_depth >= MAX_DEPTH {
            return Err(mlua::Error::runtime("commands nested too deeply"));
        }
        let (lua, host) = (script.lua.clone(), script.host.clone());
        if self.script_depth == 0 {
            lua.set_app_data(Deadline(Instant::now() + TIME_LIMIT));
        }
        self.script_depth += 1;
        let result = lua.scope(|scope| {
            let call = scope.create_function_mut(|lua, (name, args): (String, MultiValue)| {
                Ok(match self.call_api(lua, &name, args) {
                    Ok(value) => (true, value),
                    Err(reason) => (false, Value::String(lua.create_string(reason)?)),
                })
            })?;
            let previous: Value = host.get("call")?;
            host.set("call", call)?;
            let result = body(&lua);
            host.set("call", previous)?;
            result
        });
        self.script_depth -= 1;
        result
    }

    /// `vink.*` の本体。失敗の理由は英字で返す (ステータスラインに出るため)。
    fn call_api(&mut self, lua: &Lua, name: &str, args: MultiValue) -> Result<Value, String> {
        let bad = |error: mlua::Error| format!("bad arguments: {}", message_of(&error));
        match name {
            "map" => {
                let (modes, lhs, rhs): (Value, String, String) =
                    lua.unpack_multi(args).map_err(bad)?;
                self.script_map(modes, &lhs, &rhs)?;
                Ok(Value::Nil)
            }
            "command" => {
                let (name, function): (String, Function) = lua.unpack_multi(args).map_err(bad)?;
                self.script_command(name, function)?;
                Ok(Value::Nil)
            }
            "ex" => {
                let line: String = lua.unpack_multi(args).map_err(bad)?;
                let line = line.trim_start();
                let line = line.strip_prefix(':').unwrap_or(line);
                // ビジュアルの選択は、ユーザーコマンドが終わるまで消費しない。`:fill` と
                // `:stroke` を続けて呼ぶと、2つめの対象が無くなってしまうため。
                let held = self.visual().is_some().then(|| self.state.clone());
                let result = self.run(Action::Ex(line.to_owned()));
                if let Some(state) = held
                    && matches!(self.state, ModeState::Normal)
                {
                    self.state = state;
                }
                match result {
                    Ok(Some(text)) => Ok(Value::String(
                        lua.create_string(text).map_err(|e| message_of(&e))?,
                    )),
                    Ok(None) => Ok(Value::Nil),
                    Err(error) => Err(error.to_string()),
                }
            }
            _ => Err(format!("unknown function: {name}")),
        }
    }

    /// `vink.map(mode, lhs, rhs)`。モードを全部確かめてから割り当てる。
    fn script_map(&mut self, modes: Value, lhs: &str, rhs: &str) -> Result<(), String> {
        let names: Vec<String> = match modes {
            Value::String(name) => vec![name.to_string_lossy()],
            Value::Table(list) => list
                .sequence_values::<String>()
                .collect::<mlua::Result<_>>()
                .map_err(|e| message_of(&e))?,
            _ => return Err("mode must be a string or a list of strings".into()),
        };
        let modes = names
            .iter()
            .map(|name| parse_mode(name))
            .collect::<Result<Vec<_>, _>>()?;
        let line = rhs
            .strip_prefix(':')
            .ok_or("rhs must be a ':' command line, e.g. \":fill #e76f51\"")?;
        let line = line.strip_suffix("<CR>").unwrap_or(line);
        for mode in modes {
            self.parser
                .keymap_mut()
                .bind(mode, lhs, Bind::Action(Action::Ex(line.to_owned())))
                .map_err(describe_keymap_error)?;
        }
        Ok(())
    }

    /// `vink.command(name, function)`。
    fn script_command(&mut self, name: String, function: Function) -> Result<(), String> {
        let mut chars = name.chars();
        let valid = chars.next().is_some_and(|c| c.is_ascii_uppercase())
            && chars.all(|c| c.is_ascii_alphanumeric());
        if !valid {
            return Err(format!(
                "command name must start with an uppercase letter: {name}"
            ));
        }
        let script = self.script.as_mut().ok_or("no script state")?;
        script.commands.insert(name, function);
        Ok(())
    }
}

/// モード名。vim の `:nmap` `:vmap` の頭文字に倣う。ドローモードは `d`。
fn parse_mode(name: &str) -> Result<Mode, String> {
    match name {
        "n" | "normal" => Ok(Mode::Normal),
        "v" | "visual" => Ok(Mode::Visual),
        "d" | "draw" => Ok(Mode::Draw),
        other => Err(format!("unknown mode: {other} (use \"n\", \"v\" or \"d\")")),
    }
}

/// キーマップのエラーを英字で言い直す (ステータスラインに出すため)。
fn describe_keymap_error(error: KeymapError) -> String {
    match error {
        KeymapError::Key(KeyParseError::UnterminatedAngle(keys)) => {
            format!("unterminated '<' in {keys}")
        }
        KeymapError::Key(KeyParseError::UnknownKey(name)) => format!("unknown key: <{name}>"),
        KeymapError::Empty => "empty key sequence".into(),
        KeymapError::Ambiguous(keys) => {
            format!("{keys} is a prefix of another mapping (or the other way round)")
        }
        KeymapError::Duplicate(keys) => format!("duplicate mapping: {keys}"),
    }
}

/// Lua のエラーをステータスラインに出せる1行にする。
fn script_error(error: mlua::Error) -> Error {
    let message = message_of(&error);
    Error::from(message.lines().next().unwrap_or("script error").to_owned())
}

/// 包まれた原因まで辿って、中身の文言を取り出す。
fn message_of(error: &mlua::Error) -> String {
    match error {
        mlua::Error::CallbackError { cause, .. } => message_of(cause),
        mlua::Error::SyntaxError { message, .. } | mlua::Error::RuntimeError(message) => {
            message.clone()
        }
        mlua::Error::MemoryError(_) => "script ran out of memory".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::key::Key;
    use peniko::Color;

    fn feed(editor: &mut Editor, keys: &str) {
        for key in Key::parse_seq(keys).unwrap() {
            editor.feed_key(key);
        }
    }

    /// 設定を読ませたエディタ。起動時と同じく、エラーはステータスラインに出す。
    fn configured(source: &str) -> Editor {
        let mut editor = Editor::default();
        let result = editor.run_config(source, "init.lua", true);
        editor.show(result);
        editor
    }

    fn error_text(editor: &Editor) -> String {
        let message = editor.message().expect("エラーが出ていない");
        assert!(message.is_error, "エラーではない: {}", message.text);
        message.text.clone()
    }

    /// 縦に並んだ2本の線を描く。カーソルは2本目の終点に残り、`4k` で1本目の終点へ届く。
    fn two_lines(editor: &mut Editor) {
        feed(editor, "i2l<Space><Esc>4j2h");
        feed(editor, "i2l<Space><Esc>");
    }

    fn fills(editor: &Editor) -> Vec<Option<Color>> {
        editor
            .document
            .objects_in_z_order()
            .map(|o| o.style.fill)
            .collect()
    }

    const ACCENT: Color = Color::from_rgb8(0xe7, 0x6f, 0x51);
    const INK: Color = Color::from_rgb8(0x26, 0x46, 0x53);

    #[test]
    fn mapで_コマンド行をキーに割り当てる() {
        let mut editor = configured(r##"vink.map("n", "ga", ":fill #e76f51")"##);
        assert!(editor.message().is_none());
        feed(&mut editor, "i2l<Space><Esc>ga");
        assert_eq!(fills(&editor), [Some(ACCENT)]);
    }

    #[test]
    fn mapは複数のモードに一度に割り当てられる() {
        let mut editor = configured(r##"vink.map({"n", "v"}, "ga", ":fill #e76f51<CR>")"##);
        two_lines(&mut editor);
        // ビジュアルで2本とも掠めて塗る。
        feed(&mut editor, "v4kga");
        assert_eq!(fills(&editor), [Some(ACCENT), Some(ACCENT)]);
    }

    const ACCENT_COMMAND: &str = r##"
vink.command("Accent", function(args)
  vink.ex("fill #e76f51")
  vink.ex(":stroke #264653 " .. (args or "4"))
end)
"##;

    #[test]
    fn ユーザー定義コマンドから既存のコマンドを呼ぶ() {
        let mut editor = configured(ACCENT_COMMAND);
        feed(&mut editor, "i2l<Space><Esc>:Accent 3<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        let object = editor.document.objects_in_z_order().next().unwrap();
        assert_eq!(object.style.fill, Some(ACCENT));
        assert_eq!(object.style.stroke, INK);
        assert_eq!(object.style.stroke_width, 3.0);
        // 1回の undo で1つずつ戻る (中の `:` コマンドがそれぞれ履歴に積まれる)。
        feed(&mut editor, "u");
        assert_eq!(fills(&editor), [Some(ACCENT)]);
    }

    #[test]
    fn ユーザー定義コマンドはドットで行ごと繰り返せる() {
        let mut editor = configured(ACCENT_COMMAND);
        two_lines(&mut editor);
        feed(&mut editor, ":Accent<CR>4k.");
        let strokes: Vec<Color> = editor
            .document
            .objects_in_z_order()
            .map(|o| o.style.stroke)
            .collect();
        // `.` が `:stroke` だけでなく `:Accent` 全体を繰り返している。
        assert_eq!(fills(&editor), [Some(ACCENT), Some(ACCENT)]);
        assert_eq!(strokes, [INK, INK]);
    }

    #[test]
    fn ビジュアルの選択はユーザー定義コマンドの最後まで保つ() {
        let mut editor = configured(ACCENT_COMMAND);
        two_lines(&mut editor);
        feed(&mut editor, "v4k:Accent<CR>");
        let styles: Vec<(Option<Color>, Color)> = editor
            .document
            .objects_in_z_order()
            .map(|o| (o.style.fill, o.style.stroke))
            .collect();
        assert_eq!(styles, [(Some(ACCENT), INK), (Some(ACCENT), INK)]);
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn ユーザー定義コマンドは補完に出る() {
        let editor = configured(ACCENT_COMMAND);
        let vocabulary = editor.vocabulary();
        assert!(vocabulary.commands.iter().any(|(name, _)| name == "Accent"));
    }

    #[test]
    fn コマンドが投げたエラーは行番号つきでステータスラインに出る() {
        let mut editor = configured(
            r##"
vink.command("Broken", function()
  vink.ex("fill nope")
end)
vink.command("Raise", function() error("custom failure") end)
"##,
        );
        feed(&mut editor, ":Broken<CR>");
        assert_eq!(error_text(&editor), "init.lua:3: vink.ex: bad color: nope");
        feed(&mut editor, ":Raise<CR>");
        assert_eq!(error_text(&editor), "init.lua:5: custom failure");
    }

    #[test]
    fn コマンドが返した文字列は知らせとして出る() {
        let mut editor = configured(r#"vink.command("Hello", function() return "hi" end)"#);
        feed(&mut editor, ":Hello<CR>");
        let message = editor.message().unwrap();
        assert_eq!((message.text.as_str(), message.is_error), ("hi", false));
    }

    #[test]
    fn 設定の構文エラーは起動を止めずに知らせる() {
        let source = "vink.map(\"n\", \"ga\", \":fill #e76f51\")\nlocal = 1\n";
        let mut editor = configured(source);
        assert_eq!(error_text(&editor), "init.lua:2: <name> expected near '='");
        // 構文エラーはファイル全体を読む前に見つかるので、前の行も効いていない。
        feed(&mut editor, "i2l<Space><Esc>ga");
        assert_eq!(error_text(&editor), "no mapping: ga");
    }

    #[test]
    fn 実行時エラーの前の行は効いている() {
        let mut editor =
            configured("vink.map(\"n\", \"ga\", \":fill #e76f51\")\nnil_value.x = 1\n");
        assert_eq!(
            error_text(&editor),
            "init.lua:2: attempt to index a nil value (global 'nil_value')"
        );
        feed(&mut editor, "i2l<Space><Esc>ga");
        assert_eq!(fills(&editor), [Some(ACCENT)]);
    }

    #[test]
    fn 存在しないモードや曖昧な割り当てはエラー() {
        let editor = configured(r#"vink.map("x", "ga", ":fill none")"#);
        assert_eq!(
            error_text(&editor),
            "init.lua:1: vink.map: unknown mode: x (use \"n\", \"v\" or \"d\")"
        );
        let editor = configured(r#"vink.map("n", "g", ":fill none")"#);
        assert!(error_text(&editor).contains("prefix"));
        let editor = configured(r#"vink.map("n", "ga", "fill none")"#);
        assert!(error_text(&editor).contains("rhs must be"));
        let editor = configured(r#"vink.command("lower", function() end)"#);
        assert!(error_text(&editor).contains("uppercase"));
        let editor = configured(r#"vink.map("n")"#);
        assert!(
            error_text(&editor).contains("bad arguments"),
            "{}",
            error_text(&editor)
        );
    }

    #[test]
    fn 実行時エラーと存在しないコマンド() {
        let editor = configured("undefined_function()");
        assert_eq!(
            error_text(&editor),
            "init.lua:1: attempt to call a nil value (global 'undefined_function')"
        );
        let mut editor = configured(r#"vink.command("Bad", function() vink.ex("nosuch") end)"#);
        feed(&mut editor, ":Bad<CR>");
        assert_eq!(
            error_text(&editor),
            "init.lua:1: vink.ex: unknown command: nosuch"
        );
    }

    #[test]
    fn 読み直すと消した割り当てとコマンドは残らない() {
        let mut editor = configured(ACCENT_COMMAND);
        editor
            .run_config(
                r##"vink.map("n", "ga", ":fill #e76f51")"##,
                "init.lua",
                true,
            )
            .unwrap();
        feed(&mut editor, ":Accent<CR>");
        assert_eq!(error_text(&editor), "unknown command: Accent");
        // 足して読む (`:source file`) なら前のものも残る。
        editor
            .run_config(ACCENT_COMMAND, "extra.lua", false)
            .unwrap();
        feed(&mut editor, "i2l<Space><Esc>:Accent<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert_eq!(
            editor
                .vocabulary()
                .commands
                .iter()
                .filter(|(n, _)| n == "Accent")
                .count(),
            1
        );
        feed(&mut editor, "u");
        feed(&mut editor, "ga");
        assert_eq!(fills(&editor), [Some(ACCENT)]);
    }

    #[test]
    fn sourceで設定ファイルを読み直す() {
        let dir = std::env::temp_dir().join(format!("vink-script-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("extra.lua");
        std::fs::write(&path, r##"vink.map("n", "ga", ":fill #e76f51")"##).unwrap();
        let mut editor = Editor::default();
        feed(&mut editor, &format!(":source {}<CR>", path.display()));
        assert!(editor.message().is_none(), "{:?}", editor.message());
        feed(&mut editor, "i2l<Space><Esc>ga");
        assert_eq!(fills(&editor), [Some(ACCENT)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ファイルとosには触れない() {
        let editor = configured(
            r#"
assert(io == nil and os == nil and require == nil and debug == nil)
assert(dofile == nil and loadfile == nil)
"#,
        );
        assert!(editor.message().is_none(), "{:?}", editor.message());
    }

    #[test]
    fn 自分を呼ぶコマンドは深さで止まる() {
        let mut editor = configured(r#"vink.command("Loop", function() vink.ex("Loop") end)"#);
        feed(&mut editor, ":Loop<CR>");
        assert!(error_text(&editor).contains("nested too deeply"));
        assert_eq!(editor.script_depth, 0);
    }

    #[test]
    fn 終わらない設定は時間で止まる() {
        let editor = configured("while true do end");
        assert!(
            error_text(&editor).contains("took longer"),
            "{}",
            error_text(&editor)
        );
    }

    /// 起動時間のうちスクリプトが足す分。`cargo test --release -- --ignored --nocapture 起動時間`
    #[test]
    #[ignore]
    fn 起動時間() {
        const RUNS: u32 = 200;
        let measure = |label: &str, f: &dyn Fn()| {
            let start = Instant::now();
            for _ in 0..RUNS {
                f();
            }
            println!("{label}: {:?}", start.elapsed() / RUNS);
        };
        measure("Editor::default のみ", &|| {
            std::hint::black_box(Editor::default());
        });
        measure("+ Lua の状態を作る", &|| {
            let editor = Editor {
                script: Some(Script::new().unwrap()),
                ..Editor::default()
            };
            std::hint::black_box(editor);
        });
        let small = format!(
            "{ACCENT_COMMAND}\nvink.map(\"n\", \"ga\", \":Accent\")\nvink.map({{\"n\", \"v\"}}, \"gs\", \":fill #2a9d8f\")\nvink.ex(\"set strokewidth=3\")\n"
        );
        measure(
            "+ 小さな設定 (コマンド1・割り当て2・set 1)",
            &|| {
                let mut editor = Editor::default();
                editor.run_config(&small, "init.lua", true).unwrap();
                std::hint::black_box(editor);
            },
        );
        // 呼び出し1回あたりの重さ。スコープとホスト関数を毎回作るので、その分も入る。
        let mut editor = configured(&small);
        feed(&mut editor, "i2l<Space><Esc>");
        let builtin = Instant::now();
        for _ in 0..RUNS {
            editor.run(Action::Ex("fill #e76f51".into())).unwrap();
        }
        println!(":fill を直接: {:?}", builtin.elapsed() / RUNS);
        let user = Instant::now();
        for _ in 0..RUNS {
            editor.run(Action::Ex("Accent".into())).unwrap();
        }
        println!(
            ":Accent (中で :fill と :stroke): {:?}",
            user.elapsed() / RUNS
        );
    }
}
