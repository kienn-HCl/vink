//! 設定と拡張 (M10) — 埋め込みスクリプト Rhai の結線。**素振り**。
//!
//! スクリプトからできるのは3つだけ。
//!
//! - `vink::map(mode, keys, ":cmd")` — キー割り当て。中身は `Bind::Action(Action::Ex(..))`
//! - `vink::command("Name", |args| { .. })` — ユーザー定義の `:` コマンド
//! - `vink::ex("cmd")` — `:` コマンドを1行実行する ([`Editor::run`] を通る)
//!
//! ## Editor の貸し出し
//!
//! Rhai に登録する関数は `'static` でなければならず、`&mut Editor` を捕まえられない。
//! そこで、スクリプトを走らせているあいだだけ `&mut Editor` を生ポインタにしてスレッド
//! ローカルに置き ([`lend`])、登録関数はそこから借りる ([`with_host`])。貸している間、
//! 貸した側は `lend` の引数として借用されたままなので、ほかの経路から触られることはない。
//! スクリプトの中から `vink::ex` → ユーザーコマンド → スクリプト、と入れ子になっても、
//! 内側の `lend` は外側から借りた参照を貸し直すだけなので、借用の入れ子が保たれる。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rhai::{
    AST, Array, Dynamic, Engine, EvalAltResult, FnPtr, FuncRegistration, ImmutableString, Module,
    NativeCallContext, Position,
};

use super::{Action, DONE, Editor, Error, RunResult, info};
use crate::input::key::{Key, KeyParseError};
use crate::input::keymap::{Bind, Keymap, KeymapError};
use crate::mode::Mode;

/// 1回の実行 (設定の読み込み、ユーザーコマンド1回) で許す演算の数。
///
/// 設定に無限ループを書いても起動が止まらないようにする。release で数十ms ぶん。
const MAX_OPERATIONS: u64 = 1_000_000;

/// ユーザーコマンドが `vink::ex` 経由で別のユーザーコマンドを呼ぶ入れ子の上限。
/// Rhai の呼び出し段数は1回の実行ごとに数え直されるので、ホストを挟む再帰はこちらで止める。
const MAX_DEPTH: u32 = 16;

/// スクリプトの状態。エンジンは最初に要るまで作らない (設定ファイルが無ければ作らない)。
#[derive(Default)]
pub(super) struct Scripting {
    engine: Option<Rc<Engine>>,
    commands: Vec<UserCommand>,
    /// 読み込み中のスクリプト。`vink::command` は関数をこれと一緒に覚える
    /// (Rhai のクロージャは、定義された AST が無いと呼べない)。
    loading: Option<Rc<Script>>,
    /// `print` の最後の出力。ステータスラインに出す。
    printed: Rc<RefCell<Option<String>>>,
    /// ユーザーコマンドの入れ子の深さ。
    depth: u32,
}

/// 読み込んだスクリプト1つ。
struct Script {
    ast: AST,
    /// エラーの頭に付ける名前 (パスの最後の要素)。
    file: String,
}

#[derive(Clone)]
pub(super) struct UserCommand {
    pub(super) name: String,
    func: FnPtr,
    script: Rc<Script>,
}

impl Scripting {
    fn engine(&mut self) -> Rc<Engine> {
        let printed = self.printed.clone();
        self.engine
            .get_or_insert_with(|| Rc::new(new_engine(printed)))
            .clone()
    }

    pub(super) fn find(&self, name: &str) -> Option<UserCommand> {
        self.commands.iter().find(|c| c.name == name).cloned()
    }

    pub(super) fn command_names(&self) -> impl Iterator<Item = &str> {
        self.commands.iter().map(|c| c.name.as_str())
    }

    /// ユーザーコマンドの中で動いているか。選択の消費を後回しにするのに使う。
    pub(super) fn in_command(&self) -> bool {
        self.depth > 0
    }
}

fn new_engine(printed: Rc<RefCell<Option<String>>>) -> Engine {
    let mut engine = Engine::new();
    // サンドボックス。Rhai はもともとファイルもネットワークも触れない。
    engine.set_max_operations(MAX_OPERATIONS);
    engine.set_max_call_levels(64);
    engine.set_max_expr_depths(64, 64);
    engine.set_max_string_size(1 << 20);
    engine.set_max_array_size(100_000);
    engine.set_max_map_size(100_000);
    // `import` で別のファイルを読ませない。分割を許すなら設定ディレクトリを根にした
    // FileModuleResolver に差し替える。
    engine.set_module_resolver(rhai::module_resolvers::DummyModuleResolver::new());
    engine.on_print(move |text| *printed.borrow_mut() = Some(text.to_owned()));

    // どれも副作用が本体なので「揮発性あり」で登録する。既定の `set_native_fn` は
    // 純粋・非揮発の扱いで、引数が定数だとオプティマイザがコンパイル時に呼んで畳んでしまう
    // (その時点では Editor を貸していないので、呼び出しごと消える)。
    let api = |name: &str| FuncRegistration::new(name).with_volatility(true);
    let mut vink = Module::new();
    api("map").set_into_module(
        &mut vink,
        |ctx: NativeCallContext,
         mode: ImmutableString,
         keys: ImmutableString,
         rhs: ImmutableString| {
            with_host(&ctx, |editor| {
                editor.script_map(&[mode.as_str()], &keys, &rhs)
            })
        },
    );
    // `vink::map(["n", "v"], ..)` — 複数のモードへ一度に。
    api("map").set_into_module(
        &mut vink,
        |ctx: NativeCallContext, modes: Array, keys: ImmutableString, rhs: ImmutableString| {
            let modes: Vec<String> = modes.into_iter().map(|m| m.to_string()).collect();
            let modes: Vec<&str> = modes.iter().map(String::as_str).collect();
            with_host(&ctx, |editor| editor.script_map(&modes, &keys, &rhs))
        },
    );
    api("command").set_into_module(
        &mut vink,
        |ctx: NativeCallContext, name: ImmutableString, func: FnPtr| {
            with_host(&ctx, |editor| editor.script_command(&name, func))
        },
    );
    api("ex").set_into_module(
        &mut vink,
        |ctx: NativeCallContext, line: ImmutableString| {
            let result = with_host(&ctx, |editor| editor.run(Action::Ex(line.to_string())));
            result.map(|message| match message {
                Some(text) => Dynamic::from(text),
                None => Dynamic::UNIT,
            })
        },
    );
    engine.register_static_module("vink", vink.into());
    engine
}

thread_local! {
    /// スクリプトに貸している Editor。貸していないときは null。
    static HOST: Cell<*mut Editor> = const { Cell::new(std::ptr::null_mut()) };
}

/// `f` を走らせるあいだ `editor` をスクリプトに貸す。
///
/// `editor` は呼び出しの間ずっと借用されているので、`f` はそれを捕まえられない。
/// 貸し出しの入れ子 (スクリプト → `vink::ex` → ユーザーコマンド → スクリプト) では、
/// 抜けるときに外側の値へ戻す。
fn lend<R>(editor: &mut Editor, f: impl FnOnce() -> R) -> R {
    struct Restore(*mut Editor);
    impl Drop for Restore {
        fn drop(&mut self) {
            HOST.with(|host| host.set(self.0));
        }
    }
    let _restore = Restore(HOST.with(|host| host.replace(editor)));
    f()
}

/// 貸されている Editor を借りる。スクリプトの登録関数からだけ呼ぶ。
///
/// エラーには呼び出した位置を付ける。登録関数が返したエラーに Rhai は位置を補わない。
fn with_host<T>(
    ctx: &NativeCallContext,
    f: impl FnOnce(&mut Editor) -> Result<T, Error>,
) -> Result<T, Box<EvalAltResult>> {
    let ptr = HOST.with(Cell::get);
    if ptr.is_null() {
        return Err("vink API is not available here".into());
    }
    // SAFETY: HOST が null でないのは `lend` の中だけで、そのあいだ貸した `&mut Editor` は
    // `lend` の引数として借用されたまま使われない。スレッドローカルなので他スレッドからは
    // 見えない。ここで作る参照は `f` を抜けると消え、入れ子で貸し直すときはこの参照から
    // 再借用したものを `lend` に渡す。
    let editor = unsafe { &mut *ptr };
    f(editor)
        .map_err(|error| EvalAltResult::ErrorRuntime(error.0.into(), ctx.call_position()).into())
}

/// 設定ファイルの場所。`VINK_CONFIG` で上書きできる。
fn config_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("VINK_CONFIG") {
        return Some(PathBuf::from(path));
    }
    let non_empty = |v: &std::ffi::OsString| !v.is_empty();
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA")
        .filter(non_empty)
        .map(PathBuf::from)?;
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(non_empty)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("vink").join("init.rhai"))
}

impl Editor {
    /// 起動時に設定ファイルを読む。無ければ何もしない。失敗はステータスラインに出す。
    pub fn load_startup_config(&mut self) {
        let explicit = std::env::var_os("VINK_CONFIG").is_some();
        let Some(path) = config_path() else { return };
        if !explicit && !path.exists() {
            return;
        }
        if let Err(error) = self.source_file(&path, false) {
            self.show(Err(error));
        }
    }

    /// `:source [file]` — 設定を読み直す (§4.4)。
    ///
    /// ファイルを省くと設定ファイルを読み直す。そのときは割り当てとユーザーコマンドを
    /// 既定に戻してから読むので、設定から消した割り当ては消える。ファイルを指定したときは
    /// 足すだけ (vim の `:source` と同じ)。
    pub(super) fn source(&mut self, argument: Option<&str>) -> RunResult {
        match argument {
            Some(file) => self.source_file(Path::new(file), false),
            None => {
                let path = config_path().ok_or("no config file")?;
                self.source_file(&path, true)
            }
        }
    }

    fn source_file(&mut self, path: &Path, reset: bool) -> RunResult {
        if self.scripting.loading.is_some() || self.scripting.in_command() {
            return Err("cannot :source from a script".into());
        }
        let file = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into(),
        );
        let text = std::fs::read_to_string(path)
            .map_err(|error| Error::from(format!("{}: {error}", path.display())))?;
        let engine = self.scripting.engine();
        // 構文エラーなら何も変えずに戻る。読み直しで今の割り当てを失わないように。
        let ast = engine.compile(&text).map_err(|error| {
            let position = error.1;
            Error::from(located(&file, position, &error.0.to_string()))
        })?;
        if reset {
            self.parser.set_keymap(Keymap::default());
            self.scripting.commands.clear();
        }
        let script = Rc::new(Script { ast, file });
        self.scripting.loading = Some(script.clone());
        self.scripting.printed.take();
        let result = lend(self, || engine.run_ast(&script.ast));
        self.scripting.loading = None;
        result.map_err(|error| script_error(&script.file, error))?;
        match self.scripting.printed.take() {
            Some(text) => info(text),
            None => info(format!("sourced {}", script.file)),
        }
    }

    /// ユーザーコマンドを1回実行する。
    ///
    /// 中で何回編集しても1つの undo 単位にする (マクロと同じ)。ビジュアルから呼ばれたら、
    /// 選択集合は最後まで残し、全部の `vink::ex` が同じ選択を対象にする。
    pub(super) fn call_user_command(
        &mut self,
        command: &UserCommand,
        argument: Option<&str>,
    ) -> RunResult {
        if self.scripting.depth >= MAX_DEPTH {
            return Err("user commands nested too deeply".into());
        }
        let engine = self.scripting.engine();
        let argument = argument.unwrap_or("").to_owned();
        self.scripting.depth += 1;
        self.scripting.printed.take();
        self.history.begin_group();
        let result = lend(self, || {
            let ast = &command.script.ast;
            match command
                .func
                .call::<Dynamic>(&engine, ast, (argument.clone(),))
            {
                // 引数を取らないクロージャ (`|| { .. }`) も受ける。
                Err(error) if matches!(*error, EvalAltResult::ErrorFunctionNotFound(..)) => {
                    command.func.call::<Dynamic>(&engine, ast, ())
                }
                other => other,
            }
        });
        self.history.end_group();
        self.scripting.depth -= 1;
        let value = result.map_err(|error| script_error(&command.script.file, error))?;
        if !self.scripting.in_command() {
            self.consume_selection();
        }
        match value
            .into_string()
            .ok()
            .or_else(|| self.scripting.printed.take())
        {
            Some(text) if !text.is_empty() => info(text),
            _ => DONE,
        }
    }

    /// `vink::map` の中身。
    fn script_map(&mut self, modes: &[&str], keys: &str, rhs: &str) -> Result<(), Error> {
        let modes = modes
            .iter()
            .map(|name| parse_mode(name))
            .collect::<Result<Vec<_>, _>>()?;
        // 右辺は今のところ `:` コマンド1行だけ。キー列 (`dd`) は将来のために空けておく。
        let line = rhs
            .strip_prefix(':')
            .ok_or_else(|| Error::from(format!("rhs must start with ':' (got \"{rhs}\")")))?;
        // vim の癖で `<CR>` を付けても通す。
        let line = line
            .strip_suffix("<CR>")
            .or_else(|| line.strip_suffix("<Enter>"))
            .unwrap_or(line)
            .trim();
        Key::parse_seq(keys).map_err(|error| key_error(keys, &error))?;
        for mode in modes {
            self.parser
                .keymap_mut()
                .bind(mode, keys, Bind::Action(Action::Ex(line.to_owned())))
                .map_err(|error| keymap_error(keys, &error))?;
        }
        Ok(())
    }

    /// `vink::command` の中身。同じ名前があれば置き換える (読み直しで二重にならない)。
    fn script_command(&mut self, name: &str, func: FnPtr) -> Result<(), Error> {
        // 組み込みと衝突しないよう、vim と同じく大文字で始める。
        let valid = name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && name.chars().all(|c| c.is_ascii_alphanumeric());
        if !valid {
            return Err(format!(
                "bad command name: \"{name}\" (must start with an uppercase letter)"
            )
            .into());
        }
        let script = self
            .scripting
            .loading
            .clone()
            .ok_or("vink::command can only be called while loading a script")?;
        let command = UserCommand {
            name: name.to_owned(),
            func,
            script,
        };
        match self.scripting.commands.iter_mut().find(|c| c.name == name) {
            Some(existing) => *existing = command,
            None => self.scripting.commands.push(command),
        }
        Ok(())
    }
}

fn parse_mode(name: &str) -> Result<Mode, Error> {
    match name {
        "n" | "normal" => Ok(Mode::Normal),
        "v" | "visual" => Ok(Mode::Visual),
        "d" | "draw" => Ok(Mode::Draw),
        _ => Err(format!("unknown mode: \"{name}\" (use \"n\", \"v\" or \"d\")").into()),
    }
}

/// ステータスラインは英字に限るので、キーマップのエラーは英語で言い直す。
fn keymap_error(keys: &str, error: &KeymapError) -> Error {
    match error {
        KeymapError::Key(error) => key_error(keys, error),
        KeymapError::Empty => "empty key sequence".into(),
        KeymapError::Ambiguous(_) => {
            format!("\"{keys}\" conflicts with a longer or shorter mapping").into()
        }
        KeymapError::Duplicate(_) => format!("\"{keys}\" is mapped twice").into(),
    }
}

fn key_error(keys: &str, error: &KeyParseError) -> Error {
    match error {
        KeyParseError::UnterminatedAngle(_) => format!("unclosed '<' in \"{keys}\"").into(),
        KeyParseError::UnknownKey(name) => format!("unknown key <{name}> in \"{keys}\"").into(),
    }
}

/// `init.rhai:3:9: message` の形にする (コンパイラと同じ)。
fn located(file: &str, position: Position, message: &str) -> String {
    match (position.line(), position.position()) {
        (Some(line), Some(column)) => format!("{file}:{line}:{column}: {message}"),
        (Some(line), None) => format!("{file}:{line}: {message}"),
        _ => format!("{file}: {message}"),
    }
}

/// 実行時エラーを1行にする。クロージャの中で起きたものは、包みを剥いで元の位置を出す。
#[allow(
    clippy::boxed_local,
    reason = "Rhai がエラーを Box で返すので、そのまま受ける"
)]
fn script_error(file: &str, error: Box<EvalAltResult>) -> Error {
    let mut error = *error;
    while let EvalAltResult::ErrorInFunctionCall(_, _, inner, _)
    | EvalAltResult::ErrorInModule(_, inner, _) = error
    {
        error = *inner;
    }
    let position = error.take_position();
    let message = match error {
        // `throw "..."` と、vink の API が返したエラー。
        EvalAltResult::ErrorRuntime(value, _) => value.to_string(),
        other => other.to_string(),
    };
    located(file, position, &message).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Layer, RotatedRect, Shape, Style};
    use kurbo::{Point, Rect};
    use peniko::Color;

    fn feed(editor: &mut Editor, keys: &str) {
        for key in Key::parse_seq(keys).unwrap() {
            editor.feed_key(key);
        }
    }

    /// 中心と一辺を指定した矩形を並べたエディタ。
    fn editor_with_squares(centers: &[Point], side: f64) -> Editor {
        let mut editor = Editor::default();
        let mut layer = Layer::new("layer0");
        for &center in centers {
            let rect = RotatedRect::new(Rect::from_center_size(center, (side, side)), 0.0);
            let object = editor
                .document
                .new_object(Shape::Rect(rect), Style::default());
            layer.objects.push(object);
        }
        editor.document.replace_layers(vec![layer]);
        editor
    }

    /// 設定の文字列を一時ファイルに書いて読ませる。
    /// テストは並んで走るので、ファイルごとに別のディレクトリを使う。
    fn write_temp(name: &str, text: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vink-script-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn load(editor: &mut Editor, name: &str, text: &str) -> RunResult {
        editor.source_file(&write_temp(name, text), false)
    }

    /// カーソルの下に矩形を1つ置いたエディタ。
    fn editor_with_rect() -> Editor {
        let cursor = Editor::default().cursor();
        editor_with_squares(&[cursor], 16.0)
    }

    fn fill_under_cursor(editor: &Editor) -> Option<Color> {
        editor
            .document
            .objects_in_z_order()
            .next()
            .and_then(|o| o.style.fill)
    }

    fn message(editor: &Editor) -> Option<(String, bool)> {
        editor.message().map(|m| (m.text.clone(), m.is_error))
    }

    #[test]
    fn mapでキーにコマンドを割り当てる() {
        let mut editor = editor_with_rect();
        load(
            &mut editor,
            "init.rhai",
            r##"vink::map("n", "ga", ":fill #e76f51");"##,
        )
        .unwrap();
        feed(&mut editor, "ga");
        assert_eq!(
            fill_under_cursor(&editor),
            Some(Color::from_rgb8(0xe7, 0x6f, 0x51))
        );
    }

    #[test]
    fn mapは複数のモードと既存キーの上書きを受ける() {
        let mut editor = editor_with_rect();
        load(
            &mut editor,
            "init.rhai",
            r##"vink::map(["n", "v"], "x", ":fill #00ff00<CR>");"##,
        )
        .unwrap();
        // 既定の `x` (カーソル直下の削除) が置き換わる。
        feed(&mut editor, "x");
        assert_eq!(editor.document.object_count(), 1);
        assert_eq!(
            fill_under_cursor(&editor),
            Some(Color::from_rgb8(0, 255, 0))
        );
    }

    #[test]
    fn ユーザーコマンドは補完に出てvink_exで既存のコマンドを呼ぶ() {
        let mut editor = editor_with_rect();
        load(
            &mut editor,
            "init.rhai",
            r##"
            let accent = "#e76f51";
            vink::command("Accent", |args| {
                vink::ex("fill " + accent);
                vink::ex("stroke #000000 " + args);
            });
            "##,
        )
        .unwrap();
        assert!(
            editor
                .vocabulary()
                .commands
                .iter()
                .any(|(n, _)| n == "Accent")
        );
        feed(&mut editor, ":Accent 5<CR>");
        assert_eq!(message(&editor), None);
        let object = editor.document.objects_in_z_order().next().unwrap();
        assert_eq!(object.style.fill, Some(Color::from_rgb8(0xe7, 0x6f, 0x51)));
        assert_eq!(object.style.stroke_width, 5.0);
        // 2つの編集が1回の undo で戻る。
        feed(&mut editor, "u");
        let object = editor.document.objects_in_z_order().next().unwrap();
        assert_eq!(object.style.fill, None);
    }

    #[test]
    fn ユーザーコマンドはドットで繰り返せる() {
        let mut editor =
            editor_with_squares(&[Point::new(400.0, 304.0), Point::new(480.0, 304.0)], 16.0);
        load(
            &mut editor,
            "init.rhai",
            r##"vink::command("Red", || vink::ex("fill #ff0000"));"##,
        )
        .unwrap();
        feed(&mut editor, ":Red<CR>10l.");
        let fills: Vec<_> = editor
            .document
            .objects_in_z_order()
            .map(|o| o.style.fill)
            .collect();
        assert_eq!(fills, vec![Some(Color::from_rgb8(255, 0, 0)); 2]);
    }

    #[test]
    fn コマンドのエラーは行番号付きでステータスラインに出る() {
        let mut editor = editor_with_rect();
        load(
            &mut editor,
            "init.rhai",
            "vink::command(\"Bad\", |args| {\n    vink::ex(\"fill #zz\");\n});\n\
             vink::command(\"Throw\", || throw \"custom failure\");",
        )
        .unwrap();
        feed(&mut editor, ":Bad<CR>");
        assert_eq!(
            message(&editor),
            // 位置は `vink::ex` の関数名を指す。
            Some(("init.rhai:2:11: bad color: #zz".to_owned(), true))
        );
        feed(&mut editor, ":Throw<CR>");
        assert_eq!(
            message(&editor),
            Some(("init.rhai:4:27: custom failure".to_owned(), true))
        );
    }

    #[test]
    fn 設定のエラーは起動を止めずに分かる形で返る() {
        let mut editor = Editor::default();
        // 構文エラー。
        let error = load(
            &mut editor,
            "init.rhai",
            "vink::map(\"n\", \"ga\" \":fill\");",
        )
        .unwrap_err();
        assert!(error.0.starts_with("init.rhai:1:"), "{error}");
        // 存在しないモード名。
        let error = load(
            &mut editor,
            "init.rhai",
            "let x = 1;\nvink::map(\"i\", \"ga\", \":fill #ff0000\");",
        )
        .unwrap_err();
        assert_eq!(
            error.0,
            "init.rhai:2:7: unknown mode: \"i\" (use \"n\", \"v\" or \"d\")"
        );
        // 曖昧な割り当て (`g` は `gg` の接頭辞)。
        let error = load(&mut editor, "init.rhai", "vink::map(\"n\", \"g\", \":w\");").unwrap_err();
        assert!(error.0.contains("conflicts"), "{error}");
        // 無限ループは演算回数の上限で止まる。
        let error = load(&mut editor, "init.rhai", "loop {}").unwrap_err();
        assert!(error.0.contains("Too many operations"), "{error}");
    }

    #[test]
    fn 自分を呼ぶユーザーコマンドは深さで止まる() {
        let mut editor = Editor::default();
        load(
            &mut editor,
            "init.rhai",
            r#"vink::command("Loop", || vink::ex("Loop"));"#,
        )
        .unwrap();
        feed(&mut editor, ":Loop<CR>");
        let (text, is_error) = message(&editor).unwrap();
        assert!(is_error);
        assert!(text.ends_with("user commands nested too deeply"), "{text}");
    }

    #[test]
    fn ビジュアルから呼ぶと全部の編集が選択集合に効く() {
        let mut editor =
            editor_with_squares(&[Point::new(400.0, 304.0), Point::new(480.0, 304.0)], 16.0);
        load(
            &mut editor,
            "init.rhai",
            r##"
            vink::command("Style", || {
                vink::ex("fill #ff0000");
                vink::ex("stroke #0000ff");
            });
            "##,
        )
        .unwrap();
        feed(&mut editor, "v10l:Style<CR>");
        assert_eq!(editor.mode(), Mode::Normal);
        for object in editor.document.objects_in_z_order() {
            assert_eq!(object.style.fill, Some(Color::from_rgb8(255, 0, 0)));
            assert_eq!(object.style.stroke, Color::from_rgb8(0, 0, 255));
        }
    }

    #[test]
    fn 読み直すと消した割り当てが消える() {
        let mut editor = editor_with_rect();
        load(
            &mut editor,
            "init.rhai",
            r##"vink::map("n", "ga", ":fill #ff0000");"##,
        )
        .unwrap();
        // 設定ファイルの読み直しに当たる。中身を空にしてリセット付きで読む。
        editor
            .source_file(&write_temp("init.rhai", ""), true)
            .unwrap();
        feed(&mut editor, "ga");
        assert_eq!(message(&editor), Some(("no mapping: ga".to_owned(), true)));
    }

    #[test]
    fn 例の設定ファイルがそのまま読める() {
        let mut editor = editor_with_rect();
        let example = include_str!("../../docs/m10/init.rhai");
        load(&mut editor, "init.rhai", example).unwrap();
        assert_eq!(editor.grid, 16.0);
        feed(&mut editor, ":Accent 4<CR>");
        assert_eq!(message(&editor), None);
        feed(&mut editor, ":Spin 2<CR>");
        assert_eq!(
            message(&editor),
            Some(("rotated 2 times".to_owned(), false))
        );
    }

    /// 起動時に増える時間の目安。`cargo test --release -- --ignored --nocapture 設定の読み込み時間`
    #[test]
    #[ignore = "時間を測るだけ"]
    fn 設定の読み込み時間() {
        use std::time::Instant;
        const ROUNDS: u32 = 200;
        let example = write_temp("init.rhai", include_str!("../../docs/m10/init.rhai"));
        let measure = |label: &str, f: &dyn Fn()| {
            f();
            let start = Instant::now();
            for _ in 0..ROUNDS {
                f();
            }
            println!("{label}: {:?}", start.elapsed() / ROUNDS);
        };
        measure("Editor::default のみ", &|| {
            let _ = Editor::default();
        });
        measure(
            "設定ファイル無し (エンジンを作らない)",
            &|| {
                let mut editor = Editor::default();
                editor.load_startup_config();
            },
        );
        measure("Engine::new + vink モジュール登録", &|| {
            let _ = new_engine(Rc::default());
        });
        measure("例の設定 (init.rhai) を読む", &|| {
            let mut editor = Editor::default();
            editor.source_file(&example, false).unwrap();
        });
        let mut editor = editor_with_rect();
        editor.source_file(&example, false).unwrap();
        let accent = Key::parse_seq(":Accent 4<CR>").unwrap();
        let start = Instant::now();
        for _ in 0..ROUNDS {
            for &key in &accent {
                editor.feed_key(key);
            }
        }
        println!(
            "ユーザーコマンド :Accent 4 を1回: {:?}",
            start.elapsed() / ROUNDS
        );
    }
}
