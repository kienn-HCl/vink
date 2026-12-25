//! エディタの状態と、確定コマンドの適用。
//!
//! モードとそのモードのあいだだけ存在する状態 (作図中の点列、選択集合、変形の量、
//! コマンドラインの戻り先) は [`ModeState`] 1つにまとめてある。手で同期する旗を持たない。

use std::collections::HashMap;

use kurbo::{Affine, BezPath, Ellipse, Line, Point, Rect, Size, Vec2};

use crate::cmdline::CommandLine;
use crate::document::{Document, Leaves, Node, ObjectId, Reposition, Shape, Style};
use crate::hint::{HintOutcome, HintState, HintTarget};
use crate::history::{Command as EditCommand, CommandKind, History};
use crate::input::key::{Key, KeyCode};
use crate::input::{
    Action, DrawKind, JumpDirection, Motion, Operator, Outcome, Parser, PasteHandle, SimpleAction,
    Target, TransformAmount, TransformVerb, ViewAction,
};
use crate::mode::Mode;
use crate::view::View;

mod draw;
mod edit;
mod ex;
mod points;
mod popup;
mod script;
mod segment;
mod selection;
mod transform;
mod typing;

use draw::DrawState;
use edit::{Macros, Register};
use points::PointEditState;
pub(crate) use popup::{DrawCommand, Popup};
use selection::{TargetPolicy, VisualKind, VisualState};
use transform::PendingTransform;
use typing::TypingState;

use ex::BoolOption;
#[cfg(test)]
pub use ex::vocabulary;
use script::Script;

/// グリッド幅の既定値 (§3.3)。`:set gridwidth=N` で変更する。
pub const DEFAULT_GRID: f64 = 8.0;

/// 下敷きの濃さの既定値 (§4.4)。`:set backgroundopacity=N` で変更する。
/// 1 が元の濃さで、0 が紙の色に埋もれて見えない状態。
pub const DEFAULT_BACKGROUND_OPACITY: f32 = 0.5;

/// ジャンプリストに残す位置の数 (§4.1)。vim の `'jumplist'` と同じ 100。
const JUMP_LIST_LIMIT: usize = 100;

/// 大きく飛んだ位置の履歴 (§4.1 の `<C-o>` / `<C-i>`)。
///
/// vim のジャンプリストと同じ形。`index` は次に `<C-o>` で戻る位置の1つ後ろを指し、
/// `entries.len()` に等しいとき「履歴の末尾にいる」を表す。
#[derive(Debug, Default)]
struct JumpList {
    entries: Vec<Point>,
    index: usize,
}

impl JumpList {
    /// 飛ぶ直前の位置を積む。以降の「戻る先」は捨てる。
    fn record(&mut self, from: Point) {
        self.entries.truncate(self.index);
        // 同じ場所を続けて積んでも `<C-o>` が空振りするだけなので省く。
        if self.entries.last() != Some(&from) {
            self.entries.push(from);
            if self.entries.len() > JUMP_LIST_LIMIT {
                self.entries.remove(0);
            }
        }
        self.index = self.entries.len();
    }

    /// `<C-o>` — 1つ古い位置。`current` は今のカーソル。
    fn back(&mut self, current: Point) -> Option<Point> {
        if self.index == 0 {
            return None;
        }
        // 末尾から戻るときは今の位置も積んでおく。これがないと `<C-i>` で帰れない。
        if self.index == self.entries.len() {
            self.entries.push(current);
        }
        self.index -= 1;
        self.entries.get(self.index).copied()
    }

    /// `<C-i>` — 1つ新しい位置。
    fn forward(&mut self) -> Option<Point> {
        if self.index + 1 >= self.entries.len() {
            return None;
        }
        self.index += 1;
        self.entries.get(self.index).copied()
    }
}

/// ステータスラインに出す一時的な通知。
///
/// 本文を英字に限っているのは、同梱フォント (DejaVu Sans Mono) に CJK が
/// 入っていないため。日本語を出すには別のフォント調達が要る (§9)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub is_error: bool,
}

/// レジスタ名を待っている状態。`q` と `@` の直後は次の打鍵が名前になる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AwaitingRegister {
    Record,
    Play {
        count: u32,
    },
    /// `"` の直後 (§4.3)。次の打鍵が名前つき選択の枠名になる。ビジュアルなら覚え、
    /// ノーマルならさらに `v` を待つ。
    Selection,
    /// `"<reg>` の直後 (§4.1、ノーマル)。次に `v` が来たら枠を復元する。
    SelectionRestore {
        register: char,
    },
}

/// 打鍵をキーマップより先に横取りする入力待ち。
///
/// モードとは独立している。ヒントはノーマルでもビジュアルでも出せ、出ているあいだも
/// 下のモード (ビジュアルなら選択集合) はそのまま残る。
#[derive(Debug, Clone)]
enum PendingInput {
    /// `q` / `@` の直後。次の打鍵がレジスタ名になる。
    Register(AwaitingRegister),
    /// `f` / `F` のヒント表示中。打鍵はラベルの入力になる。
    /// オペレータの目的語としての `f` (`df<label>`) は待っているオペレータを持ち、
    /// ラベルが決まったら選んだ1つに実行する (§4.1)。
    Hint {
        state: HintState,
        operator: Option<Operator>,
    },
}

/// モードと、そのモードのあいだだけ存在する状態 (§4)。
///
/// 作図中の点列、選択集合、変形の量はそれぞれのモードの中にしか無いので、
/// モードと状態が食い違うことがない。
#[derive(Debug, Clone)]
enum ModeState {
    Normal,
    Draw(DrawState),
    Visual(VisualState),
    /// 変形動詞を押してから確定するまで (§4.1)。量の指定と確定だけを受ける。
    Transform(PendingTransform),
    /// コマンドラインの入力中 (§4.4)。抜けたときに戻る先を持つ。
    Command {
        return_to: CommandReturn,
    },
    /// キャンバスの上で文字を打っている (M13)。
    Text(TypingState),
    /// パスの頂点と制御点を動かしている (M14)。
    Points(PointEditState),
}

/// コマンドラインを抜けたときに戻る先。入れるのはノーマルとビジュアルからだけ。
///
/// ビジュアルから入ったときは選択集合ごと持っておく。`:fill` などはそれを対象にし、
/// `ESC` で抜ければ選択を保ったままビジュアルへ戻る (§4.3)。
#[derive(Debug, Clone)]
enum CommandReturn {
    Normal,
    Visual(VisualState),
}

/// 操作が失敗した理由。ステータスラインにエラーとして出す (§6)。
///
/// 本文は英字に限る ([`Message`] と同じ理由)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for Error {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl From<String> for Error {
    fn from(text: String) -> Self {
        Self(text)
    }
}

/// [`Editor::run`] の結果。成功したときは、知らせることがあれば添える
/// (`yanked 2 object(s)` など)。表示するかどうかは呼び出し側が決める。
pub type RunResult = Result<Option<String>, Error>;

/// 知らせることのない成功。
const DONE: RunResult = Ok(None);

/// 知らせることのある成功。
fn info(text: impl Into<String>) -> RunResult {
    Ok(Some(text.into()))
}

pub struct Editor {
    /// モードとその状態 (§4)。
    state: ModeState,
    /// キーマップより先に打鍵を受ける入力待ち (ヒントとレジスタ名)。
    pending: Option<PendingInput>,
    pub document: Document,
    /// スナップ用グリッドの幅 (§3.3)。
    pub grid: f64,
    /// カーソル位置。キャンバス座標で、常にグリッド交点上にある (§3.2)。
    cursor: Point,
    /// 表示領域の倍率と位置 (§4.1 の `zz` `zi` `zo`)。
    pub view: View,
    /// 大きく飛んだ位置の履歴 (§4.1 の `<C-o>` / `<C-i>`)。
    jumps: JumpList,
    /// 入力の状態機械 (§5)。
    pub parser: Parser,
    /// undoツリー (§3.1)。ドキュメントへの編集はすべてここを通す。
    history: History,
    /// `gv` で復元する直前の選択 (§4.3)。オペレータが選択を消費するときに控える。
    last_selection: Vec<ObjectId>,
    /// 名前つき選択の枠 (§4.3 の `"<reg>`)。`gv` の枠とは別に、エディタの中にだけ持つ。
    /// ドキュメントにも履歴にも入らず、ファイルにも残らない。
    named_selections: HashMap<char, Vec<ObjectId>>,
    /// `.` が繰り返す直前の編集 (§4.1)。
    ///
    /// キー列ではなく確定した操作を覚える。対象は再生時に解決し直すので、別の
    /// オブジェクトへ移ってから `.` を押せばそちらに効く。変形は確定したときの量を
    /// 持った [`Action::TransformBy`] として覚える。`:fill` などの `:` コマンドは行のまま
    /// [`Action::Ex`] として覚える (登録表の `repeatable`)。
    last_edit: Option<Action>,
    /// `.` の再生中。再生した編集で `last_edit` を上書きしないための目印。
    repeating: bool,
    /// マクロの録画と再生 (§4.1)。
    macros: Macros,
    /// ペン — 以後に描くものへ与えるスタイル (§4.4)。`:set fill=` `:set stroke=`
    /// `:set strokewidth=` で変える。既にあるオブジェクトの `:fill` `:stroke` とは別。
    pub default_style: Style,
    /// 文字のペン — 以後に置く文字のフォントと大きさ (M13)。`:set font=` `:set fontsize=` で変える。
    /// 既にある文字の `:font` `:fontsize` とは別。色は `default_style` の塗り (無ければ線) を使う。
    pub text_font: String,
    pub text_size: f64,
    /// グリッド線を描くか (§6)。`:set grid` / `zg` で切り替える。
    ///
    /// スナップの幅 (`grid`) とは別の設定。vim が `number` (真偽) と
    /// `numberwidth` (値) を分けているのと同じ形。
    pub show_grid: bool,
    /// カーソルからの相対目盛りを表示するか (§6)。`:set ruler` / `zr` で切り替える。
    ///
    /// 格子は規則的なので、いくつ離れているか読めれば `15j` で正確に動ける。
    /// vim の `relativenumber` と同じ役目。
    pub relative_ruler: bool,
    /// 今のレイヤーに絞るか (§4.4 の `:set focus`)。ほかのレイヤーの図形を薄く描き、
    /// 選択とオペレータ (カーソル直下・通過ルール・矩形選択) を今のレイヤーの図形に限る。
    /// モーションとヒントはほかのレイヤーにも止まる (描くときにつなげられるように)。
    pub focus: bool,
    /// トレース用の下敷きを描くか (§6)。`:set backgroundvisible` で切り替える。
    ///
    /// 下敷きそのもの (`Document::background`) は残すので、隠しているあいだも
    /// 保存・`u`・`:background` は下敷きを保つ。
    pub show_background: bool,
    /// 下敷きの濃さ (§6)。`:set backgroundopacity=N` で 0〜1 に変える。
    /// 紙の色を `1 - 濃さ` で重ねるので、1 なら下敷きが元の色のまま出る。
    pub background_opacity: f32,
    register: Option<Register>,
    /// コマンドラインの入力状態 — 文字列・履歴・補完 (§4.4)。
    command_line: CommandLine,
    message: Option<Message>,
    quit: bool,
    /// 閉じる操作を1回止めたか (§6)。間に打鍵や文字入力があれば数え直す。
    close_armed: bool,
    /// 設定と拡張のスクリプト (M10)。設定ファイルを読むまで作らない。
    script: Option<Script>,
    /// キャンバスの上に重ねるモーダルの窓 (§4.5)。開いているあいだは入力を一手に受ける。
    /// モードではないので下のモード (ビジュアルなら選択集合) はそのまま残る。
    pub(super) popup: Option<Popup>,
    /// スクリプトの呼び出しの入れ子の深さ。ユーザー定義コマンドが自分を呼ぶ無限再帰を止める。
    script_depth: u32,
}

impl Default for Editor {
    fn default() -> Self {
        let document = Document::default();
        let cursor = Point::new(document.canvas.width / 2.0, document.canvas.height / 2.0);
        let mut editor = Self {
            state: ModeState::Normal,
            pending: None,
            document,
            grid: DEFAULT_GRID,
            cursor,
            view: View::default(),
            jumps: JumpList::default(),
            parser: Parser::default(),
            history: History::default(),
            last_selection: Vec::new(),
            named_selections: HashMap::new(),
            last_edit: None,
            repeating: false,
            macros: Macros::default(),
            default_style: Style::default(),
            text_font: crate::text::BUNDLED_FAMILY.to_owned(),
            text_size: crate::text::DEFAULT_SIZE,
            show_grid: true,
            relative_ruler: false,
            focus: false,
            show_background: true,
            background_opacity: DEFAULT_BACKGROUND_OPACITY,
            register: None,
            command_line: CommandLine::default(),
            message: None,
            quit: false,
            close_armed: false,
            script: None,
            script_depth: 0,
            popup: None,
        };
        // キャンバス中央から始める。仕様に定めがないので暫定 (§9)。
        editor.cursor = editor.clamp_to_grid(cursor);
        editor.view.center_on(editor.cursor, editor.document.canvas);
        editor
    }
}

/// 変形中に、受け付けない打鍵へ返す案内 (§4.1)。
const TRANSFORM_IN_PROGRESS: &str = "transform in progress: ESC to confirm (then u to undo)";

impl Editor {
    pub fn cursor(&self) -> Point {
        self.cursor
    }

    /// いまのモード (§4)。キーマップの表とステータスラインの表示名はこれで引く。
    pub fn mode(&self) -> Mode {
        match &self.state {
            ModeState::Normal => Mode::Normal,
            ModeState::Draw(_) => Mode::Draw,
            ModeState::Visual(_) => Mode::Visual,
            ModeState::Transform(_) => Mode::Transform,
            ModeState::Command { .. } => Mode::Command,
            ModeState::Text(_) => Mode::Text,
            ModeState::Points(_) => Mode::Points,
        }
    }

    fn draw(&self) -> Option<&DrawState> {
        match &self.state {
            ModeState::Draw(draw) => Some(draw),
            _ => None,
        }
    }

    fn draw_mut(&mut self) -> Option<&mut DrawState> {
        match &mut self.state {
            ModeState::Draw(draw) => Some(draw),
            _ => None,
        }
    }

    /// ビジュアルの状態。ビジュアルから入ったコマンドラインの入力中も返す。
    /// そのあいだも選択集合は生きていて、`:fill` などの対象になる (§4.3)。
    fn visual(&self) -> Option<&VisualState> {
        match &self.state {
            ModeState::Visual(visual)
            | ModeState::Command {
                return_to: CommandReturn::Visual(visual),
            } => Some(visual),
            _ => None,
        }
    }

    /// ビジュアルの状態を書き換える。選択を積み増せるのはビジュアルモードの中だけ。
    fn visual_mut(&mut self) -> Option<&mut VisualState> {
        match &mut self.state {
            ModeState::Visual(visual) => Some(visual),
            _ => None,
        }
    }

    fn transform(&self) -> Option<&PendingTransform> {
        match &self.state {
            ModeState::Transform(pending) => Some(pending),
            _ => None,
        }
    }

    fn transform_mut(&mut self) -> Option<&mut PendingTransform> {
        match &mut self.state {
            ModeState::Transform(pending) => Some(pending),
            _ => None,
        }
    }

    pub fn message(&self) -> Option<&Message> {
        self.message.as_ref()
    }

    /// コマンドラインモードで入力中の文字列。
    pub fn command_line(&self) -> &str {
        self.command_line.text()
    }

    /// IME で変換中の文字列 (M13)。無ければ空。
    pub fn command_preedit(&self) -> &str {
        self.command_line.preedit()
    }

    /// 文字列をそのまま受けるモードか (M13)。コマンドラインと、キャンバスの上で文字を打つあいだ。
    ///
    /// ウィンドウ側はこれを見て IME を開け閉めする。ノーマルモードで IME が開いていると、
    /// `hjkl` が仮名になって打てなくなるため。
    pub fn accepts_text(&self) -> bool {
        if self.popup.is_some() {
            return false;
        }
        matches!(self.state, ModeState::Command { .. } | ModeState::Text(_))
    }

    /// IME で確定した文字列を受ける (M13)。文字列を受けるモードでなければ捨てる。
    ///
    /// マクロの録画中なら1文字ずつの打鍵として溜める。再生するとコマンドラインに同じ字が入る。
    pub fn feed_text(&mut self, text: &str) {
        // 閉じる操作の確認は、打鍵や文字入力のたびに数え直す (§6)。
        self.close_armed = false;
        if !self.accepts_text() {
            return;
        }
        self.message = None;
        if self.macros.recording.is_some() {
            self.macros.buffer.extend(text.chars().map(Key::char));
        }
        if let ModeState::Text(_) = self.state {
            self.type_text(text);
        } else {
            self.command_line.insert_str(text);
        }
    }

    /// IME の変換中の文字列を受ける (M13)。表示するだけで、入力には入らない。
    pub fn set_preedit(&mut self, text: &str) {
        if let ModeState::Text(_) = self.state {
            self.set_typing_preedit(text);
        } else if self.accepts_text() {
            self.command_line.set_preedit(text);
        }
    }

    /// コマンドラインの補完候補と、いま当たっている位置 (§6)。
    ///
    /// 位置が `None` なら、一覧を出しただけでまだ挿入していない。
    pub fn command_candidates(&self) -> Option<(&[String], Option<usize>)> {
        self.command_line.candidates()
    }

    /// 補完で置き換えない部分。候補の一覧を出す位置を決めるのに使う (§6)。
    pub fn command_completion_prefix(&self) -> &str {
        self.command_line.completion_prefix()
    }

    /// 最後の保存から変わっているか (§9)。履歴の保存した時点と現在位置を比べる。
    pub fn is_modified(&self) -> bool {
        self.history.is_modified()
    }

    /// `:q` が実行されたか。
    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// ウィンドウを閉じる操作 (§6)。終了してよければ true。
    ///
    /// 未保存の変更か、確定していない作図・文字・変形・点の編集があれば、1回目は
    /// 止めてエラーを出す。続けてもう一度呼ばれたら破棄して通す。間に打鍵や文字入力が
    /// あれば数え直す。モードや入力待ちは変えない。
    pub fn request_close(&mut self) -> bool {
        if !self.is_modified() && !self.has_uncommitted() {
            return true;
        }
        if self.close_armed {
            return true;
        }
        self.close_armed = true;
        self.message = Some(Message {
            text: "unsaved changes: close again to discard, :wq to save".to_owned(),
            is_error: true,
        });
        false
    }

    /// 履歴に積む前の、確定していない作図・文字・変形・点の編集があるか (§6)。
    fn has_uncommitted(&self) -> bool {
        match &self.state {
            ModeState::Draw(draw) => draw.has_uncommitted(),
            ModeState::Text(typing) => typing.has_uncommitted(),
            ModeState::Transform(_) | ModeState::Points(_) => true,
            ModeState::Normal | ModeState::Visual(_) | ModeState::Command { .. } => false,
        }
    }

    /// 入力待ちのキー列。ステータスラインの showcmd (§6) に出す。
    ///
    /// パーサが溜めている未確定の入力に、`"` の枠名待ちと、オペレータの後ろの `f`
    /// (`df<label>`) のラベル待ちを足す。`q` / `@` のレジスタ名待ちは出さない
    /// (録画中の表示 `rec @a` がすでにあり、重ねると読みにくいため)。
    pub fn pending_display(&self) -> String {
        let mut display = self.parser.pending_display().to_owned();
        match &self.pending {
            Some(PendingInput::Register(awaiting)) => match awaiting {
                AwaitingRegister::Selection => display.push('"'),
                AwaitingRegister::SelectionRestore { register } => {
                    display.push('"');
                    display.push(*register);
                }
                AwaitingRegister::Record | AwaitingRegister::Play { .. } => {}
            },
            // オペレータの後ろの `f` は、ラベルを待っているあいだ `df` のように出す。
            // 普通の `f` は今までどおり何も出さない。
            Some(PendingInput::Hint {
                operator: Some(operator),
                ..
            }) => {
                display.push_str(operator.notation());
                display.push('f');
            }
            Some(PendingInput::Hint { operator: None, .. }) | None => {}
        }
        display
    }

    /// 1打鍵を処理する。
    ///
    /// コマンドラインモードだけはキーマップを引かず、文字入力としてそのまま受ける。
    pub fn feed_key(&mut self, key: Key) {
        self.message = None;
        // 閉じる操作の確認は、打鍵のたびに数え直す (§6)。マクロの再生は
        // dispatch_key を直接通るので、ここには来ない。
        self.close_armed = false;

        // 録画中は打鍵をそのまま溜める。終わりの `q` は溜めない。
        if self.macros.recording.is_some() {
            if self.is_record_toggle(key) {
                // `1q` でも終われる。先に溜めた `1` は終わりの打鍵の一部なので落とす。
                if self.parser.has_pending() {
                    self.macros.buffer.pop();
                }
            } else {
                self.macros.buffer.push(key);
            }
        }

        let result = self.dispatch_key(key);
        self.show(result);
        // ヒントジャンプも `:move` も undo もカーソルを飛ばす。移動の経路ごとではなく
        // 打鍵の出口で一度だけ見る。未確定の入力やヒントのラベル・レジスタ名を待つあいだは、マウスで
        // 動かした先を見ながら続きを打てるよう、まだカーソルへ戻さない (§6)。
        if !self.parser.has_pending() && self.pending.is_none() {
            self.follow_cursor();
        }
    }

    /// 操作の結果をステータスラインに出す。エラーも知らせも、出すのはここだけ。
    fn show(&mut self, result: RunResult) {
        self.message = match result {
            Ok(None) => return,
            Ok(Some(text)) => Some(Message {
                text,
                is_error: false,
            }),
            Err(error) => Some(Message {
                text: error.0,
                is_error: true,
            }),
        };
    }

    /// 打鍵をモードに応じて処理する。マクロの再生もここへ流し込む。
    ///
    /// レジスタ名の待ち受けもここで見る。`@a` の中に `@b` があるような
    /// 入れ子のマクロは、再生した打鍵がこの経路を通るため。
    fn dispatch_key(&mut self, key: Key) -> RunResult {
        let result = self.dispatch_key_in_mode(key);
        // 制御点の編集では、掴んだ点がカーソルに付いて動く。移動の経路 (モーション・ヒント・
        // ジャンプ) によらず、打鍵の出口で一度だけ合わせる。
        self.follow_grabbed_point();
        result
    }

    fn dispatch_key_in_mode(&mut self, key: Key) -> RunResult {
        // ポップアップはモーダルで、開いているあいだは入力を一手に受ける (§4.5)。
        if self.popup.is_some() {
            return self.feed_popup_key(key);
        }
        // `q` / `@` の直後はレジスタ名、ヒント表示中はラベルの入力。キーマップは引かない。
        if let Some(pending) = self.pending.take() {
            return match pending {
                PendingInput::Register(awaiting) => self.take_register_name(awaiting, key),
                PendingInput::Hint { state, operator } => self.feed_hint(state, operator, key),
            };
        }
        if let ModeState::Command { .. } = self.state {
            return self.feed_command_line(key);
        }
        if let ModeState::Text(_) = self.state {
            return self.feed_typing(key);
        }
        let mode = self.mode();
        match self.parser.feed(key, mode) {
            Outcome::Action(action) => self.run(action),
            // 変形中の表にない打鍵は黙って捨てず、確定の仕方を案内する。
            Outcome::Unbound(_) if mode == Mode::Transform => Err(TRANSFORM_IN_PROGRESS.into()),
            // 溜めた入力が無いときの ESC は「念のため押す」もので、知らせると煩い。
            // 溜めた入力があれば ESC はパーサが破棄に使うので、ここに来るのはその場合だけ。
            Outcome::Unbound(_) if key == Key::special(KeyCode::Esc) => DONE,
            // 割り当ての無いキーは黙って捨てず知らせる。接頭辞の途中 (`z` だけ) は
            // `Pending` なので出ない。マクロの再生はここで止まる (vim の beep と同じ)。
            Outcome::Unbound(keys) => Err(format!("no mapping: {keys}").into()),
            Outcome::CountNotAllowed(keys) => {
                Err(format!("count is not allowed with {keys}").into())
            }
            Outcome::Pending | Outcome::Cancelled => DONE,
        }
    }

    /// 録画を終える `q` かどうか。ノーマルモードでの `q` だけが終了になる。
    ///
    /// 未確定の入力の一部 (`3q` の `q`) や、ヒントのラベル・レジスタ名・ポップアップへの
    /// 入力なら終わりではないので、ほかの打鍵と同じく記録する。落とすと再生が壊れる。
    /// カウントの 1 だけは結果を変えない (§4.1) ので、`1q` は `q` と同じに扱う。
    fn is_record_toggle(&self, key: Key) -> bool {
        self.mode() == Mode::Normal
            && key == Key::char('q')
            && self.pending.is_none()
            && self.popup.is_none()
            && matches!(self.parser.pending_display(), "" | "1")
    }

    /// 操作を1つ実行する (§5)。キー割り当て・`:` コマンド・`.`・マクロの再生は
    /// どれもここを通る。
    ///
    /// エラーは戻り値で返し、表示はしない。打鍵から呼ばれたときは [`Editor::feed_key`]
    /// がステータスラインに出す。
    pub fn run(&mut self, action: Action) -> RunResult {
        if self.mode() == Mode::Transform {
            return self.run_in_transform(action);
        }
        match action {
            Action::Move(motion) => {
                self.move_cursor(motion);
                DONE
            }
            Action::Simple { action, count } => self.apply_simple(action, count),
            Action::Operate {
                operator,
                target,
                count,
            } => self.apply_operator(operator, target, count),
            Action::TransformBy { verb, amount } => self.transform_by(verb, amount),
            Action::Ex(line) => self.execute(&line),
            Action::PlayMacro { register, count } => self.play_macro(register, count),
        }
    }

    /// 変形中の操作。量の指定と確定だけを通す (§4.1)。
    ///
    /// キーマップの変形用の表がそれ以外を持たないので、普通はここに来ない。表を
    /// 差し替えられるようにしても (M10)、掴んだスナップショットが古くならないよう
    /// ここで止める (§9)。
    fn run_in_transform(&mut self, action: Action) -> RunResult {
        match action {
            // モーションはカーソル移動ではなく変形量の指定になる。
            Action::Move(motion) => self.adjust_transform(motion),
            Action::Simple {
                action: SimpleAction::ScaleUniform { grow },
                count,
            } => self.adjust_scale_uniform(if grow { 1.0 } else { -1.0 }, count),
            Action::Simple {
                action: SimpleAction::ConfirmTransform,
                ..
            } => self.confirm_transform(),
            _ => return Err(TRANSFORM_IN_PROGRESS.into()),
        }
        DONE
    }

    fn apply_simple(&mut self, action: SimpleAction, count: u32) -> RunResult {
        match action {
            // 描く先 (今のレイヤー) が隠れているかロックされていれば入らない (§4.4)。
            SimpleAction::EnterMode(Mode::Draw) => {
                self.ensure_layer_editable(self.document.active_layer())?;
                self.start_path();
            }
            SimpleAction::EnterMode(Mode::Command) => self.open_command_line(),
            SimpleAction::EnterMode(Mode::Text) => {
                self.ensure_layer_editable(self.document.active_layer())?;
                self.start_typing();
            }
            SimpleAction::Append => return self.start_appending(),
            SimpleAction::EnterMode(_) => {}
            SimpleAction::PlaceVertex => self.place_vertex(),
            SimpleAction::UndoVertex => self.undo_vertex(),
            SimpleAction::FinishPath => self.finish_path(),
            SimpleAction::FinishAndContinue => self.finish_and_continue(),
            SimpleAction::SetDrawKind(kind) => self.set_draw_kind(kind),
            SimpleAction::Undo => return self.undo(),
            SimpleAction::SelectGroup => return self.select_group(count),
            SimpleAction::SelectLayer => return self.select_layer(),
            SimpleAction::NamedSelection => {
                self.pending = Some(PendingInput::Register(AwaitingRegister::Selection));
            }
            SimpleAction::OpenLayer => self.start_path_on_new_layer(),
            SimpleAction::Redo => return self.redo(),
            // ドキュメントを変える単発の編集は `.` の対象になる (§4.1)。
            SimpleAction::DeleteUnderCursor => {
                self.delete_under_cursor()?;
                self.remember_edit(Action::Simple { action, count: 1 });
            }
            SimpleAction::ToggleSegment => {
                self.toggle_segment()?;
                self.remember_edit(Action::Simple { action, count: 1 });
            }
            SimpleAction::Paste(handle) => {
                self.ensure_layer_editable(self.document.active_layer())?;
                self.paste(handle)?;
                self.remember_edit(Action::Simple { action, count: 1 });
            }
            SimpleAction::VisualTouch => self.start_visual(VisualKind::Touch),
            SimpleAction::VisualBlock => self.start_visual(VisualKind::Block),
            // ESC で捨てた選択も `gv` で戻せる (vim と同じ)。
            SimpleAction::CancelVisual => self.consume_selection(),
            SimpleAction::RestoreSelection => return self.restore_selection(),
            // `:set ruler!` `:set grid!` と同じ処理を通す (§4.1)。
            SimpleAction::Toggle(display) => self.set_display(display, BoolOption::Toggle),
            SimpleAction::View(action) => self.apply_view(action, count),
            SimpleAction::Jump(direction) => return self.jump_history(direction, count),
            SimpleAction::Transform(verb) => self.start_transform(verb)?,
            SimpleAction::Repeat => return self.repeat_last_edit(),
            // 制御点の編集中の `f` は、編集しているパスの点にラベルを振り直す。
            SimpleAction::Hint if self.mode() == Mode::Points => return self.label_points(),
            SimpleAction::Hint => return self.start_hint(),
            SimpleAction::EditPoints => return self.start_point_edit(),
            SimpleAction::ToggleCorner => return self.toggle_corner(),
            SimpleAction::FinishPointEdit => self.finish_point_edit(),
            SimpleAction::PointHint => return self.start_point_hint(),
            SimpleAction::MacroRecord => return self.toggle_macro_record(),
            SimpleAction::MacroPlay => {
                self.pending = Some(PendingInput::Register(AwaitingRegister::Play { count }));
            }
            // 変形中だけ意味を持つ。変形用の表にしか無いので、ここには来ない。
            SimpleAction::ScaleUniform { .. } | SimpleAction::ConfirmTransform => {}
        }
        DONE
    }

    // --- ヒントジャンプ (§4.1 の `f` `F`) ---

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
    fn start_hint(&mut self) -> RunResult {
        let objects: Vec<(Point, HintTarget)> = self
            .document
            .leaves()
            .map(|leaf| (leaf.anchor(), HintTarget::Object(leaf.id())))
            .collect();
        if objects.is_empty() {
            return Err("no objects to jump to".into());
        }
        self.pending = Some(PendingInput::Hint {
            state: HintState::labeled(objects),
            operator: None,
        });
        DONE
    }

    /// オペレータの目的語としての `f` — ラベルで選んだ1つにオペレータを実行する (§4.1)。
    ///
    /// ラベルを振るのは操作の対象に取れる葉だけ。`:set focus` のあいだは今のレイヤーの
    /// 図形だけになる。途中の図形は巻き込まない (§9)。
    pub(super) fn start_operator_hint(&mut self, operator: Operator) -> RunResult {
        let objects: Vec<(Point, HintTarget)> = self
            .document
            .leaves()
            .filter(|leaf| self.in_focus(leaf))
            .map(|leaf| (leaf.anchor(), HintTarget::Object(leaf.id())))
            .collect();
        if objects.is_empty() {
            return Err("no objects to jump to".into());
        }
        self.pending = Some(PendingInput::Hint {
            state: HintState::labeled(objects),
            operator: Some(operator),
        });
        DONE
    }

    /// `F` — カーソル直下のオブジェクトの注目点へのヒントジャンプ (§4.1)。
    ///
    /// 小文字の `f` がオブジェクトのあいだを飛ぶのに対し、オブジェクトの中を飛ぶ。
    /// 図形どうしを角や端点や中心で繋ぐための道具で、ドローモードでも効く。
    /// 注目点の種類は図形ごとに決まる ([`Object::snap_points`])。
    fn start_point_hint(&mut self) -> RunResult {
        let id = self.resolve(TargetPolicy::UnderCursor)?[0];
        let points: Vec<(Point, HintTarget)> = self
            .document
            .leaf(id)
            .map(|leaf| leaf.snap_points())
            .unwrap_or_default()
            .into_iter()
            .map(|point| (point, HintTarget::Point(point)))
            .collect();
        if points.is_empty() {
            return Err("no points to jump to".into());
        }
        // ラベルはカーソルの所の図形に付く。画面が離れていたら、出す前に戻す (§6)。
        self.follow_cursor();
        self.pending = Some(PendingInput::Hint {
            state: HintState::labeled(points),
            operator: None,
        });
        DONE
    }

    /// ヒント表示中の打鍵。ラベルの入力として扱う。
    ///
    /// 呼ばれた時点でヒントは入力待ちから外してある。続きを待つときだけ戻す。
    fn feed_hint(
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

    // --- カーソル移動 (§3.2, §3.3) ---

    /// モーションはどのモードでも「ただ移動する」だけで、副作用を持たない。
    /// ドローモードで線になるのは `Space` で頂点を打った瞬間 (§4.2)。
    ///
    /// ビジュアルモードでは、通った経路が掠めたオブジェクトを選択に加える (§4.3)。
    /// 変形中はカーソルを動かさず、変形量の指定として解釈する (§4.1)。
    fn move_cursor(&mut self, motion: Motion) {
        let path = self.motion_path(motion);
        if self.mode() == Mode::Visual {
            self.extend_selection_along(&path);
        }
        if let Some(&last) = path.last() {
            if motion.is_jump() && last != self.cursor {
                self.jumps.record(self.cursor);
            }
            self.cursor = last;
        }
    }

    /// `<C-o>` / `<C-i>` — ジャンプリストを辿る (§4.1)。
    fn jump_history(&mut self, direction: JumpDirection, count: u32) -> RunResult {
        let mut moved = false;
        for _ in 0..count.max(1) {
            let next = match direction {
                JumpDirection::Back => self.jumps.back(self.cursor),
                JumpDirection::Forward => self.jumps.forward(),
            };
            let Some(to) = next else { break };
            self.cursor = self.clamp_to_canvas(to);
            moved = true;
        }
        if !moved {
            return Err(match direction {
                JumpDirection::Back => "at the oldest jump",
                JumpDirection::Forward => "at the newest jump",
            }
            .into());
        }
        DONE
    }

    // --- ビュー (§4.1 の `zz` `zi` `zo`) ---

    /// 表示領域の大きさと DPI を伝える。ウィンドウ側から毎フレーム呼ぶ。
    pub fn set_view_area(&mut self, area: Size, dpi: f64) {
        self.view.set_area(area, dpi, self.document.canvas);
    }

    /// マウスで絵を画面上で動かす。`delta` は物理px、正の x で右、正の y で下。
    /// ビューが変わったら true。呼び出し側が再描画を決める。
    ///
    /// 打鍵ではないので、カーソルやメッセージ・入力待ち・マクロには触らない (§6)。
    pub fn pan_by(&mut self, delta: Vec2) -> bool {
        if self.popup.is_some() {
            return false;
        }
        let before = self.view;
        self.view.pan_by(delta, self.document.canvas);
        self.view != before
    }

    /// マウスで画面上の点を固定してズームする。ビューが変わったら true。
    ///
    /// 固定点は `to_canvas` で求める。余白やステータスラインの上なら、キャンバスの中へ
    /// 収めた点を使う (§6)。打鍵ではないので入力待ちやマクロには触らない。
    pub fn zoom_at(&mut self, steps: i32, screen: Point) -> bool {
        if self.popup.is_some() || steps == 0 {
            return false;
        }
        let focus = self.clamp_to_canvas(self.view.to_canvas(screen));
        let before = self.view;
        self.view.zoom_by(steps, focus, self.document.canvas);
        // 端で倍率が変わらなければ、固定点の計算で動いた端数を戻す。
        if self.view.zoom() == before.zoom() {
            self.view = before;
            return false;
        }
        true
    }

    fn apply_view(&mut self, action: ViewAction, count: u32) {
        let canvas = self.document.canvas;
        let steps = i32::try_from(count.max(1)).unwrap_or(i32::MAX);
        match action {
            ViewAction::Center => self.view.center_on(self.cursor, canvas),
            ViewAction::ZoomIn => self.view.zoom_by(steps, self.cursor, canvas),
            ViewAction::ZoomOut => self.view.zoom_by(-steps, self.cursor, canvas),
        }
    }

    /// カーソルが画面から出ないようにビューを追従させる。
    ///
    /// カーソルを動かす経路は `:move` や undo やヒントジャンプなど数が多いので、
    /// 個々の移動ではなく打鍵の出口でまとめて見る。
    fn follow_cursor(&mut self) {
        self.view
            .follow(self.cursor, self.grid, self.document.canvas);
    }

    /// キャンバス内に収めたうえでグリッド交点に載せる。位置モーションの着地に使う。
    ///
    /// キャンバス幅がグリッド幅の倍数でない場合、端に寄せると交点から外れてしまうので、
    /// 端を越えない最大の交点まで戻す。
    fn clamp_to_grid(&self, p: Point) -> Point {
        let axis = |v: f64, max: f64| {
            let snapped = (v / self.grid).round() * self.grid;
            snapped.clamp(0.0, (max / self.grid).floor() * self.grid)
        };
        Point::new(
            axis(p.x, self.document.canvas.width),
            axis(p.y, self.document.canvas.height),
        )
    }

    /// キャンバス内に収めるだけ。オブジェクトへの跳躍の着地に使う (§4.1)。
    ///
    /// 代表点をグリッドへ丸めると、狙ったオブジェクトの上から外れる。普通に描いた
    /// 図形なら代表点はもともと交点に載っているので丸めても変わらず、変形で外れた
    /// ときだけ害になる。丸めないことで、飛んだ先で編集が空振りせず、その端点から
    /// 線を引き継げる。次に hjkl を押せば交点へ戻る。
    pub(super) fn clamp_to_canvas(&self, p: Point) -> Point {
        let canvas = self.document.canvas;
        Point::new(p.x.clamp(0.0, canvas.width), p.y.clamp(0.0, canvas.height))
    }
}

#[cfg(test)]
mod tests;
