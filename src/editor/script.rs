//! 設定と拡張 (M10) — 埋め込みの Lua 5.4 (mlua)。
//!
//! 設定ファイル (`init.lua`) を読み、スクリプトに次の関数を開く (§4.4、§9)。境界は `:`
//! コマンドの文字列と Lua の表・文字列で、エディタの内部の型は見せない。
//!
//! - `vink.map(mode, lhs, rhs)` — キー割り当て。`rhs` は `:` コマンド1行
//!   (`Bind::Action(Action::Ex(..))` になる) か Lua の関数 (名前の無いユーザーコマンドとして
//!   登録する)。`mode` は `"n"` `"v"` `"i"` (`"d"` も可) か、その並び
//! - `vink.command(name, function(args) ... end)` — ユーザー定義の `:` コマンド。
//!   名前は大文字で始める (vim と同じ。組み込みと衝突しない)
//! - `vink.ex(line)` — `:` コマンドを1行実行する。[`Editor::run`] を通るので、打鍵から
//!   実行したのと同じになる。失敗すれば Lua のエラーになる
//! - `vink.layers()` — レイヤーを下から順に表で返す (§4.5)
//! - `vink.history()` — undo ツリーを表で返す (§4.5)
//! - `vink.history_goto(id)` — 履歴のその位置へ移る (`nil` で根)。新しいノードは作らない
//!
//! `print` はステータスラインに出す (Windows の release にはコンソールが無い)。
//!
//! ユーザーコマンド1回は、中で何回編集しても undo 1回・`.` 1回の単位になる。ビジュアルから
//! 呼べば、中のどの `vink.ex` も同じ選択集合に効く (選択はコマンドが終わってから消費する)。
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

use kurbo::Point;

use super::popup::{PickerAction, default_palette};
use super::{Action, Editor, Error, RunResult};
use crate::cmdline::{ArgKind, Vocabulary};
use crate::history::{GotoError, History};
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
const PRELUDE: &str = r##"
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
vink = {
  map = api("map"), command = api("command"), ex = api("ex"),
  popup = api("popup"), pick_color = api("pick_color"),
  layers = api("layers"), history = api("history"), history_goto = api("history_goto"),
}
-- 標準の print はコンソールへ書くが、Windows の release にはコンソールが無い。
-- ステータスラインへ回す。引数は空白で繋ぐ (タブはステータスラインで読めないため)。
local say = api("print")
print = function(...)
  local parts = {}
  for i = 1, select("#", ...) do
    parts[i] = tostring((select(i, ...)))
  end
  say(table.concat(parts, " "))
end
"##;

/// `vink.map` に関数を渡したときの、名前の無いユーザーコマンドの名前の頭。
///
/// `<` で始まる名前は `vink.command` では作れない (大文字始まりに限る) ので衝突しない。
/// 補完にも出さない。`.` が覚えるのはこの名前の `:` 行。
const ANONYMOUS_PREFIX: &str = "<Lua#";

/// Lua の状態と、スクリプトが足したもの。
pub(super) struct Script {
    pub(super) lua: Lua,
    /// 前置きが `vink.*` の呼び先として見るテーブル。
    host: Table,
    /// ユーザー定義の `:` コマンド。名前の順に並ぶので、補完にそのまま出せる。
    /// `vink.map` に渡した関数も `<Lua#N>` という名前でここに入る。
    commands: BTreeMap<String, Function>,
    /// 名前の無いユーザーコマンドに振った数。
    anonymous: u32,
    /// `print` で出したもの。最も外側の呼び出しが終わったときにステータスラインへ出す。
    printed: Vec<String>,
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
            anonymous: 0,
            printed: Vec::new(),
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
    ///
    /// 設定が `:resize` などでドキュメントを変えても、それは開いた時点の状態として扱う。
    /// 履歴に積んだままだと、起動した直後から未保存扱いになり `:q` が拒まれる。
    pub fn load_startup_config(&mut self) {
        let Some(path) = config_path().filter(|path| path.is_file()) else {
            return;
        };
        self.start_with_config(&path);
    }

    fn start_with_config(&mut self, path: &Path) {
        let result = self.source_file(path, true);
        self.history = History::default();
        self.last_edit = None;
        // キャンバスの大きさが変わっていれば中央も変わる。
        let canvas = self.document.canvas;
        self.cursor = self.clamp_to_grid(Point::new(canvas.width / 2.0, canvas.height / 2.0));
        self.view.center_on(self.cursor, canvas);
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
            self.popup = None;
        }
        if self.script.is_none() {
            self.script = Some(Script::new().map_err(script_error)?);
        }
        let result = self.with_host(|lua| lua.load(source).set_name(format!("@{name}")).exec());
        self.finish_script(result.map(|()| None))
    }

    /// 補完の材料。組み込みの登録表に、スクリプトが足したコマンドを加える。
    pub(super) fn vocabulary(&self) -> Vocabulary {
        let mut vocabulary = super::ex::vocabulary();
        if let Some(script) = &self.script {
            vocabulary.commands.extend(
                script
                    .commands
                    .keys()
                    .filter(|name| !name.starts_with(ANONYMOUS_PREFIX))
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
    ///
    /// 中で何回編集しても、全体で1つの undo 単位にする (マクロの再生と同じ)。入れ子の
    /// ユーザーコマンドは外側のグループに吸収される。
    pub(super) fn run_user_command(
        &mut self,
        function: Function,
        line: &str,
        argument: Option<&str>,
    ) -> RunResult {
        let previous_edit = self.last_edit.take();
        self.history.begin_group();
        let result = self.with_host(|_| function.call::<Value>(argument));
        self.history.end_group();
        // 中で `.` の対象になる編集をしたなら、行ごと覚える。`.` で `:Accent` 全体を
        // 繰り返すため。何も編集しなかったなら、前に覚えていたものへ戻す。
        // `.` の再生中は `remember_edit` が何もしないので、前のもの (= この行) へ戻る。
        match (&result, self.last_edit.is_some()) {
            (Ok(_), true) => self.last_edit = Some(Action::Ex(line.to_owned())),
            (_, false) => self.last_edit = previous_edit,
            (Err(_), true) => {}
        }
        let returned = result.map(|value| match value {
            Value::String(text) => Some(text.to_string_lossy()),
            _ => None,
        });
        let message = self.finish_script(returned)?;
        // スクリプトの実行中は選択を消費しない ([`Editor::consume_selection`])。最も外側が
        // 終わったここで消費する (§4.3)。入れ子の内側ではまだ何もしない。
        self.consume_selection();
        Ok(message)
    }

    /// スクリプトの呼び出しを終える。最も外側なら、`print` で出したものを知らせに加える。
    ///
    /// 内側 (`vink.ex` から呼ばれたユーザーコマンド) の戻り値は、外側の `vink.ex` の戻り値に
    /// なるだけで表示しない。エラーのときは `print` の分を捨てる (出せるのは1行なので)。
    fn finish_script(&mut self, result: mlua::Result<Option<String>>) -> RunResult {
        if self.script_depth > 0 {
            return result.map_err(script_error);
        }
        let printed = self
            .script
            .as_mut()
            .map(|script| std::mem::take(&mut script.printed))
            .unwrap_or_default();
        let returned = result.map_err(script_error)?;
        let lines: Vec<String> = printed.into_iter().chain(returned).collect();
        Ok((!lines.is_empty()).then(|| lines.join(" | ")))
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
                let (modes, lhs, rhs): (Value, String, Value) =
                    lua.unpack_multi(args).map_err(bad)?;
                self.script_map(modes, &lhs, rhs)?;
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
                match self.run(Action::Ex(line.to_owned())) {
                    Ok(Some(text)) => Ok(Value::String(
                        lua.create_string(text).map_err(|e| message_of(&e))?,
                    )),
                    Ok(None) => Ok(Value::Nil),
                    Err(error) => Err(error.to_string()),
                }
            }
            "print" => {
                let text: String = lua.unpack_multi(args).map_err(bad)?;
                let script = self.script.as_mut().ok_or("no script state")?;
                script.printed.push(text);
                Ok(Value::Nil)
            }
            "popup" => {
                let (opts,): (Table,) = lua.unpack_multi(args).map_err(bad)?;
                self.open_lua_popup(opts)?;
                Ok(Value::Nil)
            }
            "pick_color" => {
                let (opts,): (Table,) = lua.unpack_multi(args).map_err(bad)?;
                self.open_lua_pick_color(opts)?;
                Ok(Value::Nil)
            }
            "layers" => self.script_layers(lua),
            "history" => self.script_history(lua),
            "history_goto" => {
                let id: Value = lua.unpack_multi(args).map_err(bad)?;
                let target = match id {
                    Value::Nil => None,
                    Value::Integer(index) => match usize::try_from(index) {
                        Ok(index) => Some(index),
                        Err(_) => return Err(format!("no such history node: {index}")),
                    },
                    _ => return Err("id must be a history node id (an integer) or nil".into()),
                };
                self.history
                    .goto(target, &mut self.document)
                    .map_err(|reason| match (reason, target) {
                        (GotoError::UnknownNode, Some(id)) => {
                            format!("no such history node: {id}")
                        }
                        (GotoError::UnknownNode, None) => "no such history node".into(),
                        (GotoError::Recording, _) => {
                            "cannot jump in history while a command is editing".into()
                        }
                    })?;
                Ok(Value::Nil)
            }
            _ => Err(format!("unknown function: {name}")),
        }
    }

    /// `vink.pick_color(opts)` — 色選択の窓を開く (§4.5)。
    fn open_lua_pick_color(&mut self, opts: Table) -> Result<(), String> {
        let colors = match opts.get::<Value>("colors").map_err(|e| message_of(&e))? {
            Value::Nil => default_palette(),
            Value::Table(list) => {
                let mut colors = Vec::new();
                for item in list.sequence_values::<Value>() {
                    let item = item.map_err(|e| message_of(&e))?;
                    let Value::String(text) = item else {
                        return Err("colors must be a list of color strings".into());
                    };
                    let text = text.to_string_lossy();
                    let color = super::ex::parse_color(&text)
                        .ok_or_else(|| format!("bad color: {}", text.trim()))?;
                    colors.push(color);
                }
                if colors.is_empty() {
                    return Err("colors must not be empty".into());
                }
                colors
            }
            _ => return Err("colors must be a list of color strings".into()),
        };
        let current = match opts.get::<Value>("current").map_err(|e| message_of(&e))? {
            Value::Nil => None,
            Value::String(text) => {
                let text = text.to_string_lossy();
                Some(
                    super::ex::parse_color(&text)
                        .ok_or_else(|| format!("bad color: {}", text.trim()))?,
                )
            }
            _ => return Err("current must be a color string".into()),
        };
        let on_confirm = match opts
            .get::<Value>("on_confirm")
            .map_err(|e| message_of(&e))?
        {
            Value::Function(function) => function,
            _ => return Err("on_confirm must be a function".into()),
        };
        let on_cancel = match opts.get::<Value>("on_cancel").map_err(|e| message_of(&e))? {
            Value::Nil => None,
            Value::Function(function) => Some(function),
            _ => return Err("on_cancel must be a function".into()),
        };
        self.open_picker(
            PickerAction::Lua {
                on_confirm,
                on_cancel,
            },
            colors,
            current,
        )
        .map_err(|error| error.to_string())
    }

    /// ポップアップのコールバックを呼ぶ (§4.5)。
    ///
    /// 1回の呼び出しを undo 1単位にまとめ、時間・メモリの上限を掛ける。`.` の対象には
    /// しない (前の編集を戻す)。戻り値は Lua の値と、`print` で出た知らせ。
    pub(super) fn call_script_callback<A: mlua::IntoLuaMulti>(
        &mut self,
        function: &Function,
        args: A,
    ) -> Result<(Value, Option<String>), Error> {
        let previous_edit = self.last_edit.take();
        self.history.begin_group();
        let result = self.with_host(|_| function.call::<Value>(args));
        self.history.end_group();
        self.last_edit = previous_edit;
        match result {
            Ok(value) => {
                let printed = if self.script_depth > 0 {
                    None
                } else {
                    self.script
                        .as_mut()
                        .map(|script| std::mem::take(&mut script.printed))
                        .filter(|lines| !lines.is_empty())
                        .map(|lines| lines.join(" | "))
                };
                Ok((value, printed))
            }
            Err(error) => {
                if self.script_depth == 0
                    && let Some(script) = self.script.as_mut()
                {
                    script.printed.clear();
                }
                Err(script_error(error))
            }
        }
    }

    /// `vink.map(mode, lhs, rhs)`。モードと右辺を全部確かめてから割り当てる。
    fn script_map(&mut self, modes: Value, lhs: &str, rhs: Value) -> Result<(), String> {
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
        let line = match rhs {
            Value::String(text) => {
                let text = text.to_string_lossy();
                let line = text.strip_prefix(':').ok_or(RHS_USAGE)?;
                line.strip_suffix("<CR>").unwrap_or(line).to_owned()
            }
            // 関数は名前の無いユーザーコマンドにする。キーから見れば `:<Lua#N>` を打つのと
            // 同じなので、undo・`.`・マクロ・ビジュアルの扱いがユーザーコマンドと揃う。
            Value::Function(function) => {
                let script = self.script.as_mut().ok_or("no script state")?;
                script.anonymous += 1;
                let name = format!("{ANONYMOUS_PREFIX}{}>", script.anonymous);
                script.commands.insert(name.clone(), function);
                name
            }
            _ => return Err(RHS_USAGE.into()),
        };
        for mode in modes {
            self.parser
                .keymap_mut()
                .bind(mode, lhs, Bind::Action(Action::Ex(line.clone())))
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

    /// `vink.layers()` — レイヤーを下から順に
    /// `{ name, active, hidden, locked }` の表の並びで返す (§4.5)。
    fn script_layers(&self, lua: &Lua) -> Result<Value, String> {
        let fail = |error: mlua::Error| message_of(&error);
        let active = self.document.active_layer();
        let list = lua.create_table().map_err(fail)?;
        for (index, layer) in self.document.layers().enumerate() {
            let entry = lua.create_table().map_err(fail)?;
            // 名前は必ず付くが、`:layer` の一覧と同じく、無ければ位置で呼ぶ。
            let name = layer
                .name
                .clone()
                .unwrap_or_else(|| format!("layer{index}"));
            entry.set("name", name).map_err(fail)?;
            entry.set("active", layer.id == active).map_err(fail)?;
            entry.set("hidden", layer.hidden).map_err(fail)?;
            entry.set("locked", layer.locked).map_err(fail)?;
            list.set(index + 1, entry).map_err(fail)?;
        }
        Ok(Value::Table(list))
    }

    /// `vink.history()` — undo ツリーを
    /// `{ current, nodes = { { id, parent, label }, ... } }` で返す (§4.5)。
    ///
    /// `id` は 0 始まりの節の番号で、`nil` は何も編集していない根。
    fn script_history(&self, lua: &Lua) -> Result<Value, String> {
        let fail = |error: mlua::Error| message_of(&error);
        let history = lua.create_table().map_err(fail)?;
        history
            .set("current", self.history.current().map(|index| index as i64))
            .map_err(fail)?;
        let nodes = lua.create_table().map_err(fail)?;
        for index in 0..self.history.node_count() {
            let (parent, label) = self.history.node(index).ok_or("no such history node")?;
            let entry = lua.create_table().map_err(fail)?;
            entry.set("id", index as i64).map_err(fail)?;
            entry
                .set("parent", parent.map(|parent| parent as i64))
                .map_err(fail)?;
            entry.set("label", label).map_err(fail)?;
            nodes.set(index + 1, entry).map_err(fail)?;
        }
        history.set("nodes", nodes).map_err(fail)?;
        Ok(Value::Table(history))
    }
}

const RHS_USAGE: &str = "rhs must be a ':' command line (e.g. \":fill #e76f51\") or a function";

/// モード名。vim の `:nmap` `:vmap` の頭文字に倣う。
///
/// ドローモードは `i` と `d` の両方を受ける。`i` で入るモードで、vim/Neovim の利用者は
/// 挿入モードを `"i"` と書く。`d` は vink での名前 (draw) から。
fn parse_mode(name: &str) -> Result<Mode, String> {
    match name {
        "n" | "normal" => Ok(Mode::Normal),
        "v" | "visual" => Ok(Mode::Visual),
        "i" | "d" | "draw" => Ok(Mode::Draw),
        other => Err(format!(
            "unknown mode: {other} (use \"n\", \"v\", \"i\" or \"d\")"
        )),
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
pub(super) fn message_of(error: &mlua::Error) -> String {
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
        editor.document.objects().map(|o| o.style.fill).collect()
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
        let object = editor.document.objects().next().unwrap();
        assert_eq!(object.style.fill, Some(ACCENT));
        assert_eq!(object.style.stroke, Some(INK));
        assert_eq!(object.style.stroke_width, 3.0);
    }

    #[test]
    fn ユーザー定義コマンド1回はundo1回で戻る() {
        let mut editor = configured(&format!(
            "{ACCENT_COMMAND}\nvink.command(\"Twice\", function() vink.ex(\"Accent\"); vink.ex(\"move 8 0\") end)"
        ));
        feed(&mut editor, "i2l<Space><Esc>");
        let state = |editor: &Editor| {
            let object = editor.document.objects().next().unwrap();
            (object.anchor(), object.style.fill, object.style.stroke)
        };
        let drawn = state(&editor);
        // 入れ子のユーザーコマンドも外側の1回にまとまる。
        feed(&mut editor, ":Twice<CR>");
        assert_ne!(state(&editor), drawn);
        feed(&mut editor, "u");
        assert_eq!(state(&editor), drawn);
        feed(&mut editor, "<C-r>");
        let object = editor.document.objects().next().unwrap();
        assert_eq!(
            (object.style.fill, object.style.stroke),
            (Some(ACCENT), Some(INK))
        );
        assert_eq!(object.anchor(), drawn.0 + kurbo::Vec2::new(8.0, 0.0));
    }

    #[test]
    fn ユーザー定義コマンドはドットで行ごと繰り返せる() {
        let mut editor = configured(ACCENT_COMMAND);
        two_lines(&mut editor);
        feed(&mut editor, ":Accent<CR>4k.");
        let strokes: Vec<Option<Color>> =
            editor.document.objects().map(|o| o.style.stroke).collect();
        // `.` が `:stroke` だけでなく `:Accent` 全体を繰り返している。
        assert_eq!(fills(&editor), [Some(ACCENT), Some(ACCENT)]);
        assert_eq!(strokes, [Some(INK), Some(INK)]);
    }

    #[test]
    fn ビジュアルの選択はユーザー定義コマンドの最後まで保つ() {
        let mut editor = configured(ACCENT_COMMAND);
        two_lines(&mut editor);
        feed(&mut editor, "v4k:Accent<CR>");
        let styles: Vec<(Option<Color>, Option<Color>)> = editor
            .document
            .objects()
            .map(|o| (o.style.fill, o.style.stroke))
            .collect();
        assert_eq!(
            styles,
            [(Some(ACCENT), Some(INK)), (Some(ACCENT), Some(INK))]
        );
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn ビジュアルで割り当てたキーからでも選択は最後まで保つ() {
        // 別の実装で、最初の `vink.ex` が選択を消費して2つめ以降がカーソル直下に効いた。
        // キーの割り当てから呼ぶと `:` を通らず、ビジュアルのまま実行される。
        let source = format!(
            r##"{ACCENT_COMMAND}
vink.map("v", "ga", ":Accent")
vink.map("v", "gb", function()
  vink.ex("fill #264653")
  vink.ex("stroke #e76f51")
end)
"##
        );
        for (keys, fill, stroke) in [("ga", ACCENT, INK), ("gb", INK, ACCENT)] {
            let mut editor = configured(&source);
            two_lines(&mut editor);
            feed(&mut editor, &format!("v4k{keys}"));
            assert!(editor.message().is_none(), "{:?}", editor.message());
            let styles: Vec<(Option<Color>, Option<Color>)> = editor
                .document
                .objects()
                .map(|o| (o.style.fill, o.style.stroke))
                .collect();
            assert_eq!(
                styles,
                [(Some(fill), Some(stroke)), (Some(fill), Some(stroke))],
                "{keys}"
            );
            // 終わったら選択を消費してノーマルへ。`gv` で戻せる。
            assert_eq!(editor.mode(), Mode::Normal);
            feed(&mut editor, "gv");
            assert_eq!(editor.visual().unwrap().selection.len(), 2);
        }
    }

    #[test]
    fn 割り当てた関数は名前の無いユーザーコマンドとして動く() {
        let mut editor = configured(
            r##"vink.map("n", "ga", function() vink.ex("fill #e76f51"); vink.ex("stroke #264653") end)"##,
        );
        two_lines(&mut editor);
        feed(&mut editor, "ga");
        // undo は1回、`.` は関数ごと繰り返す。
        feed(&mut editor, "u");
        assert_eq!(fills(&editor), [None, None]);
        feed(&mut editor, "ga4k.");
        let styles: Vec<(Option<Color>, Option<Color>)> = editor
            .document
            .objects()
            .map(|o| (o.style.fill, o.style.stroke))
            .collect();
        assert_eq!(
            styles,
            [(Some(ACCENT), Some(INK)), (Some(ACCENT), Some(INK))]
        );
        // 補完には出さない。
        let vocabulary = editor.vocabulary();
        assert!(!vocabulary.commands.iter().any(|(n, _)| n.starts_with('<')));
    }

    #[test]
    fn 割り当てた関数のエラーもステータスラインに出る() {
        let mut editor =
            configured("vink.map(\"n\", \"ga\", function()\n  vink.ex(\"fill #e76f51\")\nend)");
        feed(&mut editor, "ga");
        assert_eq!(
            error_text(&editor),
            "init.lua:2: vink.ex: no object under the cursor"
        );
    }

    #[test]
    fn printはステータスラインに出る() {
        let editor = configured(r#"print("loaded", 3, nil)"#);
        let message = editor.message().unwrap();
        assert_eq!(
            (message.text.as_str(), message.is_error),
            ("loaded 3 nil", false)
        );

        let mut editor = configured(
            r#"
vink.command("Talk", function() print("one"); print("two"); return "done" end)
vink.command("Fail", function() print("lost"); error("boom") end)
vink.command("Outer", function() print("outer"); vink.ex("Talk") end)
"#,
        );
        feed(&mut editor, ":Talk<CR>");
        assert_eq!(editor.message().unwrap().text, "one | two | done");
        // エラーのときはエラーだけを出す。
        feed(&mut editor, ":Fail<CR>");
        assert_eq!(error_text(&editor), "init.lua:3: boom");
        // 入れ子の内側の print も外側の終わりにまとめて出る。内側の戻り値は出ない。
        feed(&mut editor, ":Outer<CR>");
        assert_eq!(editor.message().unwrap().text, "outer | one | two");
    }

    #[test]
    fn 起動時の設定による編集は開いた時点の状態になる() {
        let dir = std::env::temp_dir().join(format!("vink-startup-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("init.lua");
        std::fs::write(&path, r#"vink.ex("resize 1600x1200")"#).unwrap();
        let mut editor = Editor::default();
        editor.start_with_config(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert_eq!(editor.document.canvas, kurbo::Size::new(1600.0, 1200.0));
        // 未保存扱いにせず、undo でも戻らない。カーソルは新しい中央へ。
        assert!(!editor.is_modified());
        feed(&mut editor, "u");
        assert_eq!(editor.document.canvas, kurbo::Size::new(1600.0, 1200.0));
        assert_eq!(editor.cursor(), Point::new(800.0, 600.0));
    }

    #[test]
    fn スクリプトの中でモードを変える操作は巻き戻さない() {
        let mut editor = configured(r#"vink.command("Fresh", function() vink.ex("enew!") end)"#);
        two_lines(&mut editor);
        feed(&mut editor, "v4k:Fresh<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert_eq!(editor.mode(), Mode::Normal);
        assert_eq!(editor.document.leaf_count(), 0);
    }

    #[test]
    fn docsの設定例はそのまま読める() {
        let mut editor = configured(include_str!("../../docs/init.lua"));
        let message = editor.message().unwrap();
        assert_eq!(
            (message.text.as_str(), message.is_error),
            ("init.lua loaded", false)
        );
        assert_eq!(editor.grid, 10.0);
        feed(&mut editor, "i2l<Space><Esc>gs");
        let object = editor.document.objects().next().unwrap();
        assert_eq!(
            (object.style.fill, object.style.stroke_width),
            (Some(Color::from_rgb8(0x2a, 0x9d, 0x8f)), 8.0)
        );
        feed(&mut editor, ":Fine 0<CR>");
        assert_eq!(error_text(&editor), "init.lua:28: usage: :Fine [width]");
        feed(&mut editor, ":Fine<CR>");
        assert_eq!(editor.message().unwrap().text, "grid width 4");
    }

    #[test]
    fn ドローモードはiでもdでも指せる() {
        for mode in ["i", "d", "draw"] {
            let mut editor = configured(&format!(
                r##"vink.map("{mode}", "ga", ":set fill=#e76f51")"##
            ));
            assert!(editor.message().is_none(), "{mode}: {:?}", editor.message());
            // 作図中に割り当てを打ち、ペンを変えてから確定する。
            feed(&mut editor, "i2lga<Space><Esc>");
            assert_eq!(fills(&editor), [Some(ACCENT)], "{mode}");
            // ノーマルには割り当たっていない。
            feed(&mut editor, "ga");
            assert_eq!(error_text(&editor), "no mapping: ga", "{mode}");
        }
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
            "init.lua:1: vink.map: unknown mode: x (use \"n\", \"v\", \"i\" or \"d\")"
        );
        let editor = configured(r#"vink.map("n", "g", ":fill none")"#);
        assert!(error_text(&editor).contains("prefix"));
        let editor = configured(r#"vink.map("n", "ga", "fill none")"#);
        assert!(error_text(&editor).contains("rhs must be"));
        let editor = configured(r#"vink.map("n", "ga", 42)"#);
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

    // --- ポップアップと色選択 (§4.5) ---

    use crate::editor::DrawCommand;

    fn popup_text(editor: &Editor) -> String {
        editor
            .popup()
            .expect("ポップアップが開いていない")
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// ポップアップの文字を上から順に。
    fn popup_texts(editor: &Editor) -> Vec<String> {
        editor
            .popup()
            .expect("ポップアップが開いていない")
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// 選んでいる行 (塗りの矩形の y)。行の位置 = 行番号 × 18。
    fn popup_selected_row(editor: &Editor) -> Option<f64> {
        editor
            .popup()
            .expect("ポップアップが開いていない")
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::Fill { y, .. } => Some(*y),
                _ => None,
            })
    }

    #[test]
    fn popupは描画コマンドを確かめて開く() {
        let editor = configured(
            r##"
vink.popup({
  title = "Test",
  width = 100, height = 50,
  render = function(state)
    return {
      { kind = "fill", x = 0, y = 0, w = 100, h = 20, color = "#112233" },
      { kind = "frame", x = 1, y = 2, w = 10, h = 10, color = "#445566" },
      { kind = "line", x1 = 0, y1 = 0, x2 = 10, y2 = 10, color = "#778899" },
      { kind = "line", x1 = 0, y1 = 0, x2 = 10, y2 = 10, color = "#778899", width = 3 },
      { kind = "text", x = 2, y = 12, text = "hi", color = "#aabbcc" },
      { kind = "swatch", x = 5, y = 5, w = 10, h = 10, color = "#ddeeff" },
    }
  end,
})
"##,
        );
        assert!(editor.message().is_none(), "{:?}", editor.message());
        let popup = editor.popup().expect("開いている");
        assert_eq!(popup.title.as_deref(), Some("Test"));
        assert_eq!((popup.width, popup.height), (100.0, 50.0));
        assert_eq!(popup.commands.len(), 6);
        match &popup.commands[3] {
            DrawCommand::Line { width, .. } => assert_eq!(*width, 3.0),
            other => panic!("line ではない: {other:?}"),
        }
        match &popup.commands[4] {
            DrawCommand::Text { text, .. } => assert_eq!(text, "hi"),
            other => panic!("text ではない: {other:?}"),
        }
        // モードは変わらず、文字も受けない。
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(!editor.accepts_text());
    }

    const COUNTER_POPUP: &str = r##"
result = {}
vink.popup({
  title = "count",
  width = 80, height = 20,
  state = { count = 0 },
  render = function(s)
    return { { kind = "text", x = 0, y = 12, text = "n=" .. s.count, color = "#ffffff" } }
  end,
  keys = {
    ["+"] = function(s) s.count = s.count + 1 end,
    ["x"] = function() return "close" end,
  },
  on_confirm = function(s) result.confirmed = s.count end,
  on_cancel = function(s) result.cancelled = s.count end,
})
vink.command("Confirmed", function() return tostring(result.confirmed) end)
vink.command("Cancelled", function() return tostring(result.cancelled) end)
"##;

    #[test]
    fn popupのキーで状態を変え描き直し確定で同じ表を渡す() {
        let mut editor = configured(COUNTER_POPUP);
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert_eq!(popup_text(&editor), "n=0");
        // 窓が入力を一手に受ける。`i` も `j` も下のモードへ届かない。
        let cursor = editor.cursor();
        feed(&mut editor, "ij");
        assert_eq!(editor.mode(), Mode::Normal);
        assert_eq!(editor.cursor(), cursor);
        assert_eq!(popup_text(&editor), "n=0");

        feed(&mut editor, "++");
        assert!(editor.popup().is_some());
        assert_eq!(popup_text(&editor), "n=2");
        // 知らないキーは黙って捨てる。
        feed(&mut editor, "z");
        assert!(editor.message().is_none());
        assert_eq!(popup_text(&editor), "n=2");

        // Enter は閉じてから on_confirm を呼ぶ。状態の表は同じもの。
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none());
        assert!(editor.message().is_none(), "{:?}", editor.message());
        feed(&mut editor, ":Confirmed<CR>");
        assert_eq!(editor.message().unwrap().text, "2");
    }

    #[test]
    fn popupのescはon_cancelを呼んでから閉じる() {
        let mut editor = configured(COUNTER_POPUP);
        feed(&mut editor, "+<Esc>");
        assert!(editor.popup().is_none());
        assert!(editor.message().is_none(), "{:?}", editor.message());
        feed(&mut editor, ":Cancelled<CR>");
        assert_eq!(editor.message().unwrap().text, "1");
        // Esc を呼んだら確定は呼ばれない。
        feed(&mut editor, ":Confirmed<CR>");
        assert_eq!(editor.message().unwrap().text, "nil");
    }

    #[test]
    fn popupのcloseで返すとon_cancelは呼ばない() {
        let mut editor = configured(
            r##"
vink.popup({
  width = 10, height = 10,
  render = function() return {} end,
  keys = { ["x"] = function() return "close" end },
  on_cancel = function() error("should not be called") end,
})
"##,
        );
        feed(&mut editor, "x");
        assert!(editor.popup().is_none());
        assert!(editor.message().is_none(), "{:?}", editor.message());
    }

    #[test]
    fn popupのキー処理のエラーは窓を開いたまま知らせる() {
        let mut editor = configured(
            r##"
vink.popup({
  width = 10, height = 10,
  render = function() return {} end,
  keys = { ["e"] = function() error("boom") end },
})
"##,
        );
        feed(&mut editor, "e");
        assert!(editor.popup().is_some(), "窓は開いたまま");
        assert!(error_text(&editor).contains("boom"));
    }

    #[test]
    fn popupの確定のエラーは閉じたあとに知らせる() {
        let mut editor = configured(
            r##"
vink.popup({
  width = 10, height = 10,
  render = function() return {} end,
  on_confirm = function() error("bad confirm") end,
})
"##,
        );
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none(), "先に閉じる");
        assert!(error_text(&editor).contains("bad confirm"));
    }

    #[test]
    fn popupの取り消しのエラーは窓を開いたまま知らせる() {
        let mut editor = configured(
            r##"
vink.popup({
  width = 10, height = 10,
  render = function() return {} end,
  on_cancel = function() error("bad cancel") end,
})
"##,
        );
        feed(&mut editor, "<Esc>");
        assert!(editor.popup().is_some(), "窓は開いたまま");
        assert!(error_text(&editor).contains("bad cancel"));
    }

    #[test]
    fn popupは開いているあいだ別のpopupを開けない() {
        let mut editor = configured(
            r##"
vink.popup({
  width = 10, height = 10,
  render = function() return {} end,
  keys = {
    ["p"] = function()
      vink.popup({ width = 10, height = 10, render = function() return {} end })
    end,
    ["c"] = function()
      vink.pick_color({ on_confirm = function() end })
    end,
  },
})
"##,
        );
        feed(&mut editor, "p");
        assert!(editor.popup().is_some());
        assert!(error_text(&editor).contains("already open"));
        feed(&mut editor, "c");
        assert!(editor.popup().is_some());
        assert!(error_text(&editor).contains("already open"));
    }

    #[test]
    fn popupの描画コマンドの誤りはエラーになる() {
        let bad_renders = [
            "return 42",
            r#"return { { kind = "fill", x = 0, y = 0, w = 10, h = 10, color = "nope" } }"#,
            r#"return { { kind = "nope", x = 0, y = 0 } }"#,
            r#"return { { kind = "fill", x = 0, y = 0, w = 10, h = 10 } }"#,
            r##"return { { kind = "fill", x = "a", y = 0, w = 10, h = 10, color = "#000000" } }"##,
            r##"return { { kind = "fill", x = 0, y = 0, w = -1, h = 10, color = "#000000" } }"##,
            r##"return { { kind = "line", x1 = 0, y1 = 0, x2 = 1, y2 = 1, color = "#000000", width = 0 } }"##,
            r##"return { { kind = "text", x = 0, y = 0, text = 3, color = "#000000" } }"##,
        ];
        for render in bad_renders {
            let source = format!(
                "vink.popup({{ width = 10, height = 10, render = function() {render} end }})"
            );
            let editor = configured(&source);
            let message = error_text(&editor);
            assert!(message.contains("vink.popup"), "{render}: {message}");
            assert!(editor.popup().is_none(), "{render}");
        }
    }

    #[test]
    fn popupの描き直しの誤りは窓を開いたまま知らせる() {
        let mut editor = configured(
            r##"
vink.popup({
  width = 10, height = 10,
  state = { broken = false },
  render = function(s)
    if s.broken then
      return { { kind = "fill", x = 0, y = 0, w = 10, h = 10, color = "nope" } }
    end
    return {}
  end,
  keys = { ["b"] = function(s) s.broken = true end },
})
"##,
        );
        feed(&mut editor, "b");
        assert!(editor.popup().is_some(), "窓は開いたまま");
        assert!(error_text(&editor).contains("bad color"));
    }

    #[test]
    fn popupの引数とキーを確かめる() {
        let bad = [
            "vink.popup()",
            "vink.popup({ height = 10, render = function() return {} end })",
            "vink.popup({ width = -1, height = 10, render = function() return {} end })",
            "vink.popup({ width = 10, height = 10 })",
            "vink.popup({ width = 10, height = 10, render = 1 })",
            "vink.popup({ width = 10, height = 10, render = function() return {} end, title = 1 })",
            "vink.popup({ width = 10, height = 10, render = function() return {} end, state = 1 })",
            "vink.popup({ width = 10, height = 10, render = function() return {} end, on_confirm = 1 })",
            r##"vink.popup({ width = 10, height = 10, render = function() return {} end, keys = { ["gg"] = function() end } })"##,
            r##"vink.popup({ width = 10, height = 10, render = function() return {} end, keys = { ["<Esc>"] = function() end } })"##,
            r##"vink.popup({ width = 10, height = 10, render = function() return {} end, keys = { ["<CR>"] = function() end } })"##,
            r##"vink.popup({ width = 10, height = 10, render = function() return {} end, keys = { ["<Nope>"] = function() end } })"##,
            r##"vink.popup({ width = 10, height = 10, render = function() return {} end, keys = { ["x"] = 1 } })"##,
        ];
        for source in bad {
            let editor = configured(source);
            assert!(editor.message().is_some_and(|m| m.is_error), "{source}");
            assert!(editor.popup().is_none(), "{source}");
        }
    }

    #[test]
    fn popupのコールバックはundo1回にまとまりドットの対象にならない() {
        let source = r##"
vink.command("Open", function()
  vink.popup({
    width = 10, height = 10,
    render = function() return {} end,
    keys = {
      ["a"] = function()
        vink.ex("fill #e76f51")
        vink.ex("stroke #264653")
      end,
    },
  })
end)
"##;
        let mut editor = configured(source);
        two_lines(&mut editor);
        feed(&mut editor, ":fill #00ff00<CR>");
        assert_eq!(fills(&editor), [None, Some(Color::from_rgb8(0, 255, 0))]);
        feed(&mut editor, ":Open<CR>");
        assert!(editor.popup().is_some());
        feed(&mut editor, "a");
        assert_eq!(fills(&editor), [None, Some(ACCENT)]);
        let strokes: Vec<Option<Color>> =
            editor.document.objects().map(|o| o.style.stroke).collect();
        assert_eq!(strokes, [Some(Color::BLACK), Some(INK)]);
        feed(&mut editor, "<Esc>");
        // `.` はポップアップの前の `:fill #00ff00` のまま。
        feed(&mut editor, ".");
        assert_eq!(fills(&editor), [None, Some(Color::from_rgb8(0, 255, 0))]);
        // 1回の undo でキーの処理の中の2つの編集がまとめて戻る。
        feed(&mut editor, "uu");
        assert_eq!(fills(&editor), [None, Some(Color::from_rgb8(0, 255, 0))]);
        let strokes: Vec<Option<Color>> =
            editor.document.objects().map(|o| o.style.stroke).collect();
        assert_eq!(strokes, [Some(Color::BLACK), Some(Color::BLACK)]);
    }

    #[test]
    fn 確定コールバックの編集もundo1回にまとまる() {
        let mut editor = configured(
            r##"
vink.command("Open", function()
  vink.popup({
    width = 10, height = 10,
    render = function() return {} end,
    on_confirm = function()
      vink.ex("fill #e76f51")
      vink.ex("stroke #264653")
    end,
  })
end)
"##,
        );
        two_lines(&mut editor);
        feed(&mut editor, ":Open<CR>");
        assert!(editor.popup().is_some());
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none());
        let styles: Vec<(Option<Color>, Option<Color>)> = editor
            .document
            .objects()
            .map(|o| (o.style.fill, o.style.stroke))
            .collect();
        assert_eq!(
            styles,
            [(None, Some(Color::BLACK)), (Some(ACCENT), Some(INK))]
        );
        feed(&mut editor, "u");
        let styles: Vec<(Option<Color>, Option<Color>)> = editor
            .document
            .objects()
            .map(|o| (o.style.fill, o.style.stroke))
            .collect();
        assert_eq!(
            styles,
            [(None, Some(Color::BLACK)), (None, Some(Color::BLACK))]
        );
    }

    #[test]
    fn pick_colorは色を選んで確定するとhexを渡す() {
        let mut editor = configured(
            r##"
picked = {}
function open_pick()
  vink.pick_color({
    colors = { "#ff0000", "#00ff00", "#0000ff" },
    current = "#00ff00",
    on_confirm = function(hex) picked.confirm = hex end,
    on_cancel = function() picked.cancel = true end,
  })
end
vink.command("Pick", function() open_pick() end)
vink.command("Picked", function()
  return tostring(picked.confirm) .. "/" .. tostring(picked.cancel)
end)
"##,
        );
        feed(&mut editor, ":Pick<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        let popup = editor.popup().expect("開いている");
        assert_eq!(popup.title.as_deref(), Some("#00ff00"));
        assert_eq!(popup.commands.len(), 4, "3色と選択の枠");
        // 端で止まる。
        feed(&mut editor, "l");
        assert_eq!(editor.popup().unwrap().title.as_deref(), Some("#0000ff"));
        feed(&mut editor, "l");
        assert_eq!(editor.popup().unwrap().title.as_deref(), Some("#0000ff"));
        feed(&mut editor, "h");
        assert_eq!(editor.popup().unwrap().title.as_deref(), Some("#00ff00"));
        feed(&mut editor, "j");
        assert_eq!(editor.popup().unwrap().title.as_deref(), Some("#00ff00"));
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none());
        assert!(editor.message().is_none(), "{:?}", editor.message());
        feed(&mut editor, ":Picked<CR>");
        assert_eq!(editor.message().unwrap().text, "#00ff00/nil");

        // 取り消すと on_cancel を呼び、確定は呼ばない。
        feed(&mut editor, ":Pick<CR>");
        feed(&mut editor, "l<Esc>");
        assert!(editor.popup().is_none());
        feed(&mut editor, ":Picked<CR>");
        assert_eq!(editor.message().unwrap().text, "#00ff00/true");
    }

    #[test]
    fn pick_colorは既定の32色を使う() {
        let editor = configured(
            r#"
vink.pick_color({ on_confirm = function() end })
"#,
        );
        assert!(editor.message().is_none(), "{:?}", editor.message());
        let popup = editor.popup().expect("開いている");
        assert_eq!(popup.title.as_deref(), Some("#000000"));
        assert_eq!(popup.commands.len(), 33, "32色と選択の枠");
    }

    #[test]
    fn pick_colorの確定のエラーは閉じたあとに知らせる() {
        let mut editor = configured(
            r#"
vink.pick_color({ on_confirm = function() error("bad color pick") end })
"#,
        );
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none());
        assert!(error_text(&editor).contains("bad color pick"));
    }

    #[test]
    fn pick_colorの取り消しのエラーは窓を開いたまま知らせる() {
        let mut editor = configured(
            r#"
vink.pick_color({
  on_confirm = function() end,
  on_cancel = function() error("bad cancel") end,
})
"#,
        );
        feed(&mut editor, "<Esc>");
        assert!(editor.popup().is_some());
        assert!(error_text(&editor).contains("bad cancel"));
    }

    #[test]
    fn pick_colorの引数を確かめる() {
        let bad = [
            "vink.pick_color()",
            "vink.pick_color({})",
            "vink.pick_color({ on_confirm = 1 })",
            "vink.pick_color({ colors = 1, on_confirm = function() end })",
            "vink.pick_color({ colors = {}, on_confirm = function() end })",
            r##"vink.pick_color({ colors = { "#ff0000", "nope" }, on_confirm = function() end })"##,
            r#"vink.pick_color({ colors = { 1 }, on_confirm = function() end })"#,
            r#"vink.pick_color({ current = "nope", on_confirm = function() end })"#,
            r#"vink.pick_color({ on_confirm = function() end, on_cancel = 1 })"#,
        ];
        for source in bad {
            let editor = configured(source);
            assert!(editor.message().is_some_and(|m| m.is_error), "{source}");
            assert!(editor.popup().is_none(), "{source}");
        }
    }

    #[test]
    fn pick_colorのコールバックの編集はundo1回にまとまる() {
        let mut editor = configured(
            r##"
vink.command("Pick", function()
  vink.pick_color({
    colors = { "#e76f51" },
    on_confirm = function(hex)
      vink.ex("fill " .. hex)
      vink.ex("stroke #264653")
    end,
  })
end)
"##,
        );
        two_lines(&mut editor);
        feed(&mut editor, ":Pick<CR>");
        assert!(editor.popup().is_some());
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none());
        let styles: Vec<(Option<Color>, Option<Color>)> = editor
            .document
            .objects()
            .map(|o| (o.style.fill, o.style.stroke))
            .collect();
        assert_eq!(
            styles,
            [(None, Some(Color::BLACK)), (Some(ACCENT), Some(INK))]
        );
        feed(&mut editor, "u");
        let styles: Vec<(Option<Color>, Option<Color>)> = editor
            .document
            .objects()
            .map(|o| (o.style.fill, o.style.stroke))
            .collect();
        assert_eq!(
            styles,
            [(None, Some(Color::BLACK)), (None, Some(Color::BLACK))]
        );
    }

    #[test]
    fn pick_colorは表示中のpopupの間は開けない() {
        let mut editor = configured(
            r#"
vink.popup({
  width = 10, height = 10,
  render = function() return {} end,
  keys = { ["c"] = function() vink.pick_color({ on_confirm = function() end }) end },
})
"#,
        );
        feed(&mut editor, "c");
        assert!(editor.popup().is_some());
        assert!(error_text(&editor).contains("already open"));
    }

    /// `vink.layers()` の中身を1行にして返すコマンド。`名前+位置+表示+ロック` を下から順に。
    const LAYERS_COMMAND: &str = r#"
vink.command("Layers", function()
  local parts = {}
  for _, layer in ipairs(vink.layers()) do
    parts[#parts + 1] = layer.name
      .. (layer.active and "*" or "-")
      .. (layer.hidden and "h" or "-")
      .. (layer.locked and "l" or "-")
  end
  return table.concat(parts, ",")
end)
"#;

    #[test]
    fn layersはレイヤーを下から順に返す() {
        let mut editor = configured(LAYERS_COMMAND);
        // 起動直後は1枚だけで、今のレイヤー。
        feed(&mut editor, ":Layers<CR>");
        assert_eq!(editor.message().unwrap().text, "layer0*--");

        // 2枚目を描いて作り、名前・表示・ロックを変える。
        feed(&mut editor, "o2l<Space><Esc>");
        feed(&mut editor, ":layername sky<CR>");
        feed(&mut editor, ":layerhide<CR>");
        feed(&mut editor, ":layerlock 1<CR>");
        feed(&mut editor, ":Layers<CR>");
        assert_eq!(
            editor.message().unwrap().text,
            "layer0--l,sky*h-",
            "下から順に、layer0 はロック、sky は今のレイヤーで隠している"
        );
    }

    /// `vink.history()` の中身を1行にして返すコマンド。`現在位置|節…`。
    const TREE_COMMAND: &str = r#"
vink.command("Tree", function()
  local h = vink.history()
  local parts = {}
  for _, node in ipairs(h.nodes) do
    parts[#parts + 1] = node.id .. ":" .. (node.parent or "root") .. ":" .. node.label
  end
  return (h.current or "root") .. "|" .. table.concat(parts, ",")
end)
"#;

    #[test]
    fn historyはundoツリーの形を返す() {
        let mut editor = configured(TREE_COMMAND);
        // 何も編んでいなければ根で、節は無い。
        feed(&mut editor, ":Tree<CR>");
        assert_eq!(editor.message().unwrap().text, "root|");

        two_lines(&mut editor);
        feed(&mut editor, ":Tree<CR>");
        assert_eq!(editor.message().unwrap().text, "1|0:root:insert,1:0:insert");

        // undo してから別の編集をすると、同じ親から枝が分かれる。
        feed(&mut editor, "u4ji2l<Space><Esc>");
        feed(&mut editor, ":Tree<CR>");
        assert_eq!(
            editor.message().unwrap().text,
            "2|0:root:insert,1:0:insert,2:0:insert"
        );
    }

    /// 葉の上端を下から順に。枝ごとにどの線が残っているかの比べに使う。
    fn tops(editor: &Editor) -> Vec<f64> {
        let mut tops: Vec<f64> = editor
            .document
            .leaves()
            .map(|leaf| leaf.bounding_box().y0)
            .collect();
        tops.sort_by(|a, b| a.partial_cmp(b).unwrap());
        tops
    }

    const GOTO_COMMAND: &str =
        r#"vink.command("Goto", function(args) vink.history_goto(tonumber(args)) end)"#;

    #[test]
    fn history_gotoで枝をまたいで移る() {
        let mut editor = configured(GOTO_COMMAND);
        two_lines(&mut editor);
        let branch1 = tops(&editor);
        // undo してから下へずらして描き直すので、別の枝の線は位置が違う。
        feed(&mut editor, "u4ji2l<Space><Esc>");
        let branch2 = tops(&editor);
        assert_ne!(branch1, branch2);
        assert_eq!(editor.document.leaf_count(), 2);

        // 別の枝へ。移れたら知らせは出ない。
        feed(&mut editor, ":Goto 1<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert_eq!(tops(&editor), branch1);
        // 根へ。何も描いていない状態。
        feed(&mut editor, ":Goto<CR>");
        assert_eq!(editor.document.leaf_count(), 0);
        // 根から目的の枝へ一気に進む。
        feed(&mut editor, ":Goto 2<CR>");
        assert_eq!(tops(&editor), branch2);
        // 今の位置へは何もしない。
        feed(&mut editor, ":Goto 2<CR>");
        assert_eq!(tops(&editor), branch2);
        // 知らない節はエラーで何も変わらない。
        feed(&mut editor, ":Goto 99<CR>");
        assert_eq!(
            error_text(&editor),
            "init.lua:1: vink.history_goto: no such history node: 99"
        );
        assert_eq!(tops(&editor), branch2);
        // 移ったあとも `u` は今の位置から戻る。
        feed(&mut editor, "u");
        assert_eq!(tops(&editor), vec![branch1[0]]);
    }

    #[test]
    fn history_gotoは未保存の判定に反映される() {
        let mut editor = configured(GOTO_COMMAND);
        feed(&mut editor, "i2l<Space><Esc>");
        editor.history.mark_saved();
        feed(&mut editor, "i2l<Space><Esc>");
        assert!(editor.is_modified());
        // 保存した節へ戻れば未保存ではなくなる (`u` と同じ)。
        feed(&mut editor, ":Goto 0<CR>");
        assert!(!editor.is_modified());
        feed(&mut editor, ":Goto 1<CR>");
        assert!(editor.is_modified());
        feed(&mut editor, ":Goto 0<CR>");
        assert!(!editor.is_modified());
    }

    #[test]
    fn history_gotoの引数の誤りはエラー() {
        for (source, expected) in [
            (
                "vink.history_goto(1.5)",
                "id must be a history node id (an integer) or nil",
            ),
            (
                "vink.history_goto(\"x\")",
                "id must be a history node id (an integer) or nil",
            ),
            ("vink.history_goto(-1)", "no such history node: -1"),
            ("vink.history_goto(0)", "no such history node: 0"),
        ] {
            let editor = configured(source);
            let message = error_text(&editor);
            assert!(message.contains(expected), "{source}: {message}");
            assert!(message.contains("vink.history_goto"), "{source}: {message}");
        }
    }

    #[test]
    fn 編集の途中ではhistory_gotoは移れない() {
        let mut editor = configured(
            r#"vink.command("Busy", function() vink.ex("resize 100x100"); vink.history_goto(nil) end)"#,
        );
        let canvas = editor.document.canvas;
        feed(&mut editor, ":Busy<CR>");
        assert_eq!(
            error_text(&editor),
            "init.lua:1: vink.history_goto: cannot jump in history while a command is editing"
        );
        // 失敗するまでの `:resize` は積まれているので、`u` で戻る。
        assert_ne!(editor.document.canvas, canvas);
        feed(&mut editor, "u");
        assert_eq!(editor.document.canvas, canvas);
    }

    /// `docs/init.lua` の `:Layers` の例。レイヤーの一覧・切り替え・隠す・ロック。
    #[test]
    fn docsのレイヤーパネルの例() {
        let mut editor = configured(include_str!("../../docs/init.lua"));
        // 2枚目のレイヤーを作り、名前を変える。下から layer0, sky。
        feed(&mut editor, "o2l<Space><Esc>");
        feed(&mut editor, ":layername sky<CR>");
        // gl にも割り当ててある。初期選択は今のレイヤー (sky)。
        feed(&mut editor, "gl");
        assert_eq!(
            popup_texts(&editor),
            vec!["  layer0", "* sky"],
            "下から順に、* が今のレイヤー"
        );
        assert_eq!(popup_selected_row(&editor), Some(18.0));
        // j は端で止まり、k で下の行へ。
        feed(&mut editor, "j");
        assert_eq!(popup_selected_row(&editor), Some(18.0));
        feed(&mut editor, "k");
        assert_eq!(popup_selected_row(&editor), Some(0.0));
        // h で隠す。表示は fresh な vink.layers() から作り直される。
        feed(&mut editor, "h");
        assert_eq!(popup_texts(&editor), vec!["  layer0 (hidden)", "* sky"]);
        feed(&mut editor, "h");
        // l でロック。どちらもキーを押すたびに切り替わる。
        feed(&mut editor, "l");
        assert_eq!(popup_texts(&editor), vec!["  layer0 (locked)", "* sky"]);
        feed(&mut editor, "l");
        assert_eq!(popup_texts(&editor), vec!["  layer0", "* sky"]);
        // Enter で選んだレイヤー (layer0) へ切り替えて閉じる。
        let bottom = editor.document.layers().next().unwrap().id;
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none());
        assert_eq!(editor.document.active_layer(), bottom);
        // Esc で閉じる。
        feed(&mut editor, "gh");
        assert!(editor.popup().is_some());
        feed(&mut editor, "<Esc>");
        assert!(editor.popup().is_none());
    }

    /// `docs/init.lua` の `:History` の例。undo ツリーの一覧と history_goto での移動。
    #[test]
    fn docsの履歴の例() {
        let mut editor = configured(include_str!("../../docs/init.lua"));
        two_lines(&mut editor);
        // 節は線2本で親子。字下げが深さ、* が今の位置、初期選択は今の位置。
        feed(&mut editor, "gh");
        assert_eq!(
            popup_texts(&editor),
            vec![" (start)", "   insert", "*    insert"]
        );
        assert_eq!(popup_selected_row(&editor), Some(36.0));
        // k で根まで戻り、Enter でそこへ移る。窓は閉じる。
        feed(&mut editor, "kk");
        assert_eq!(popup_selected_row(&editor), Some(0.0));
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none());
        assert_eq!(editor.document.leaf_count(), 0);
        // 開き直すと今の位置は根。j で2つ目の節へ進み、Enter で線2本に戻る。
        feed(&mut editor, "gh");
        assert_eq!(
            popup_texts(&editor),
            vec!["*(start)", "   insert", "     insert"]
        );
        feed(&mut editor, "jj");
        feed(&mut editor, "<CR>");
        assert_eq!(editor.document.leaf_count(), 2);
        // Esc で閉じる。
        feed(&mut editor, "gh");
        feed(&mut editor, "<Esc>");
        assert!(editor.popup().is_none());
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
