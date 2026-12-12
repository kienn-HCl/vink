//! エディタの状態と、確定コマンドの適用。
//!
//! モードとそのモードのあいだだけ存在する状態 (作図中の点列、選択集合、変形の量、
//! コマンドラインの戻り先) は [`ModeState`] 1つにまとめてある。手で同期する旗を持たない。

use std::collections::HashMap;
use std::path::PathBuf;

use vello::kurbo::{Affine, BezPath, Ellipse, Line, Point, Rect, Size, Vec2};
use vello::peniko::Color;

use crate::cmdline::{self, CommandLine};
use crate::document::{Document, Object, ObjectId, Placement, Shape, Style, StylePatch, ZIndex};
use crate::hint::{self, Hint, HintOutcome, HintState};
use crate::history::{Command as EditCommand, CommandKind, History};
use crate::input::key::{Key, KeyCode};
use crate::input::{
    Command, Display, DrawKind, JumpDirection, Motion, Operator, Outcome, Parser, PasteHandle,
    SimpleAction, Target, TransformVerb, ViewAction,
};
use crate::mode::Mode;
use crate::svg;
use crate::view::View;

/// グリッド幅の既定値 (§3.3)。`:set gridwidth=N` で変更する。
pub const DEFAULT_GRID: f64 = 8.0;

/// 変形の倍率の下限 (§4.1)。1押しぶんの 1%。
///
/// 0 を跨がせない。倍率 0 では図形が点や線に潰れ、矩形はパスへ降格し、
/// そこから先の拡大でも元の形に戻らない (§9)。
const MIN_SCALE: f64 = 0.01;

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

/// ヤンクしたオブジェクトの控え。
///
/// 位置は絶対座標のまま、z順に並べて保持する。`origin` はヤンクしたときのカーソルで、
/// `p` の持ち手になる。絶対座標のまま持つので、どの持ち手で貼っても
/// 複数オブジェクトの相対配置は保たれる (§4.1)。
#[derive(Debug, Clone)]
struct Register {
    objects: Vec<Object>,
    origin: Point,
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

/// マクロの状態 (§4.1)。
///
/// ドットリピートが「編集コマンドの繰り返し」なのに対し、マクロは打鍵そのものを
/// 記録して流し直す。移動もモード遷移も含めて再現できる。
#[derive(Debug, Clone, Default)]
struct Macros {
    /// 録画中のレジスタ名。
    recording: Option<char>,
    /// 録画中に溜めている打鍵。
    buffer: Vec<Key>,
    registers: HashMap<char, Vec<Key>>,
    /// 再生の入れ子の深さ。マクロが自分自身を呼ぶ形を止めるために数える。
    depth: u32,
}

/// マクロ再生の入れ子をここまでに制限する。
/// 自己再帰を書けてしまうため、際限なく潜らせない。
const MACRO_MAX_DEPTH: u32 = 32;

/// レジスタ名を待っている状態。`q` と `@` の直後は次の打鍵が名前になる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AwaitingRegister {
    Record,
    Play { count: u32 },
}

/// 打鍵をキーマップより先に横取りする入力待ち。
///
/// モードとは独立している。ヒントはノーマルでもビジュアルでも出せ、出ているあいだも
/// 下のモード (ビジュアルなら選択集合) はそのまま残る。
#[derive(Debug, Clone)]
enum PendingInput {
    /// `q` / `@` の直後。次の打鍵がレジスタ名になる。
    Register(AwaitingRegister),
    /// `f` のヒント表示中。打鍵はラベルの入力になる。
    Hint(HintState),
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

/// 操作が対象をどう決めるか (§3.2)。対象を取る操作はどれもこのどちらかを宣言する。
///
/// どちらも、対象が無ければエラーにして何も変えない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetPolicy {
    /// 暗黙の対象。ビジュアル (とそこから入ったコマンドライン) では選択集合、
    /// それ以外ではカーソル直下。選択が空でもカーソル直下には落ちない。
    Implicit,
    /// カーソル直下だけ。`x`。
    UnderCursor,
}

/// `.` で繰り返せる編集 (§4.1)。
///
/// キー列ではなく確定したコマンドを覚える。§4.1 が「直前の編集コマンドを
/// カーソル位置/現選択に対して繰り返す」と書いているとおり、対象は再生時に
/// 解決し直すので、別のオブジェクトへ移ってから `.` を押せばそちらに効く。
#[derive(Debug, Clone)]
enum RepeatableEdit {
    /// オペレータ + 目的語。
    Operator { operator: Operator, target: Target },
    /// 単発の編集 (`x` `p` `P`)。
    Simple(SimpleAction),
    /// 変形。確定したときの量をそのまま適用する。
    Transform {
        verb: TransformVerb,
        delta: Vec2,
        scale: Vec2,
        angle: f64,
    },
}

/// ビジュアルモードの2種類 (§4.3)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualKind {
    /// `v` — 通過したオブジェクトを積み上げていく。
    Touch,
    /// `<C-v>` — アンカーとカーソルの矩形に完全に含まれるものを選ぶ。
    Block,
}

/// ビジュアルモード中だけ存在する状態 (§4.3)。
#[derive(Debug, Clone)]
struct VisualState {
    kind: VisualKind,
    /// 選択集合 (§3.2)。ビジュアルの中にしか無い。ノーマルへ戻ると消費される。
    selection: Vec<ObjectId>,
    /// `<C-v>` の矩形の基準。`v` では使わない。
    anchor: Point,
    /// `v` に入ってからのカーソルの軌跡。通過ルールの「見えない線」を可視化する (§6)。
    /// `<C-v>` は矩形そのものが見えるので使わない。
    trail: Vec<Point>,
}

/// 変形の実行中だけ存在する状態 (§4.1 の `m` `s` `r` `S` `R`)。
///
/// 確定するまでドキュメントには触らない。変形後の姿は `previews` に持ち、描画は
/// ドキュメントの同じ ID のオブジェクトの代わりにそれを見せる (オーバーレイ)。
/// 確定すると、変形前と変形後のスナップショットを1つの差し替えとして履歴に積む。
#[derive(Debug, Clone)]
struct PendingTransform {
    verb: TransformVerb,
    /// 変形の基準点。小文字はカーソル、大文字は対象自身の中心 (§4.1)。
    pivot: Point,
    /// 変形前の姿。プレビューの作り直しと、履歴の「変える前」に使う。
    originals: Vec<Object>,
    /// いまの量を掛けた姿。描画と、履歴の「変えた後」に使う。
    previews: Vec<Object>,
    /// 開始時のカーソル。`m` の取り消しでここへ戻す。
    origin_cursor: Point,
    /// `m` の移動量。
    delta: Vec2,
    /// `s` の倍率。軸ごとに持つ。
    scale: Vec2,
    /// `r` の回転角 (度)。
    angle: f64,
}

impl PendingTransform {
    /// いま指定されている変形。
    fn affine(&self) -> Affine {
        let around = |inner: Affine| {
            Affine::translate(self.pivot.to_vec2())
                * inner
                * Affine::translate(-self.pivot.to_vec2())
        };
        match self.verb {
            TransformVerb::Move => Affine::translate(self.delta),
            TransformVerb::Scale | TransformVerb::ScaleAtCenter => {
                around(Affine::scale_non_uniform(self.scale.x, self.scale.y))
            }
            TransformVerb::Rotate | TransformVerb::RotateAtCenter => {
                around(Affine::rotate(self.angle.to_radians()))
            }
        }
    }

    /// 変形前の姿に、いまの変形を掛けたもの。
    fn transformed(&self) -> Vec<Object> {
        let affine = self.affine();
        self.originals
            .iter()
            .map(|source| {
                let mut object = source.clone();
                object.apply_affine(affine);
                object
            })
            .collect()
    }

    /// ステータスラインに出す、いまの変形量。
    fn label(&self) -> String {
        match self.verb {
            TransformVerb::Move => format!("MOVE {:+}, {:+}", self.delta.x, self.delta.y),
            TransformVerb::Scale | TransformVerb::ScaleAtCenter => format!(
                "SCALE {}%, {}%",
                (self.scale.x * 100.0).round(),
                (self.scale.y * 100.0).round()
            ),
            TransformVerb::Rotate | TransformVerb::RotateAtCenter => {
                format!("ROTATE {:+}deg", self.angle)
            }
        }
    }
}

/// ドローモード中だけ存在する状態 (§4.2、頂点方式)。
///
/// hjkl は移動だけで線を確定せず、`Space` を押した位置が頂点になる。
/// ドローモードの作図状態 (§4.2)。
///
/// 確定した点の列と、各点をどう確定したかだけを持つ。図形もプレビューもここから
/// 導出するので、取り消しは末尾を落とすだけで済む。
#[derive(Debug, Clone)]
struct DrawState {
    /// 確定した点。先頭は `i` を押した位置、または `Enter` で区切った位置。
    points: Vec<Point>,
    /// `steps[i]` は `points[i]` から `points[i + 1]` を確定したときの種類。
    /// 長さは常に `points.len() - 1`。
    steps: Vec<DrawKind>,
    /// 次に確定するものの種類。`P` `R` `E` で変える。明示的に変えるまで続く。
    kind: DrawKind,
}

/// 2点を対角とする外接矩形から図形を作る。潰れているあいだは `None`。
fn shape_between(kind: DrawKind, from: Point, to: Point) -> Option<Shape> {
    let bounds = Rect::from_points(from, to);
    if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return None;
    }
    match kind {
        // パスは1本の線分としては図形にせず、続きの点と繋げて1本のパスにする。
        DrawKind::Path => None,
        DrawKind::Rect => Some(Shape::rect(bounds)),
        DrawKind::Ellipse => Some(Shape::Ellipse(Ellipse::new(
            bounds.center(),
            Vec2::new(bounds.width() / 2.0, bounds.height() / 2.0),
            0.0,
        ))),
    }
}

impl DrawState {
    fn new(start: Point) -> Self {
        Self {
            points: vec![start],
            steps: Vec::new(),
            kind: DrawKind::Path,
        }
    }

    /// 直前に確定した点。ここからカーソルまでが次の候補になる。
    fn last(&self) -> Option<Point> {
        self.points.last().copied()
    }

    /// 確定済みのぶんから図形を組み立てる。
    ///
    /// 続いたパスの区間は1本にまとめ、矩形や楕円はそこで区切って別の図形にする。
    fn shapes(&self) -> Vec<Shape> {
        let mut shapes = Vec::new();
        let mut polyline: Vec<Point> = self.points.first().copied().into_iter().collect();
        let flush = |polyline: &mut Vec<Point>, shapes: &mut Vec<Shape>| {
            if polyline.len() >= 2 {
                let mut path = BezPath::new();
                path.move_to(polyline[0]);
                for point in &polyline[1..] {
                    path.line_to(*point);
                }
                shapes.push(Shape::Path(path));
            }
            polyline.clear();
        };
        for (i, kind) in self.steps.iter().enumerate() {
            let (from, to) = (self.points[i], self.points[i + 1]);
            match kind {
                DrawKind::Path => polyline.push(to),
                _ => {
                    flush(&mut polyline, &mut shapes);
                    if let Some(shape) = shape_between(*kind, from, to) {
                        shapes.push(shape);
                    }
                    polyline.push(to);
                }
            }
        }
        flush(&mut polyline, &mut shapes);
        shapes
    }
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
    /// `.` が繰り返す直前の編集 (§4.1)。
    last_edit: Option<RepeatableEdit>,
    /// `.` の再生中。再生した編集で `last_edit` を上書きしないための目印。
    repeating: bool,
    /// マクロの録画と再生 (§4.1)。
    macros: Macros,
    /// ペン — 以後に描くものへ与えるスタイル (§4.4)。`:set fill=` `:set stroke=`
    /// `:set strokewidth=` で変える。既にあるオブジェクトの `:fill` `:stroke` とは別。
    pub default_style: Style,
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
    register: Option<Register>,
    /// コマンドラインの入力状態 — 文字列・履歴・補完 (§4.4)。
    command_line: CommandLine,
    message: Option<Message>,
    quit: bool,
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
            last_edit: None,
            repeating: false,
            macros: Macros::default(),
            default_style: Style::default(),
            show_grid: true,
            relative_ruler: false,
            register: None,
            command_line: CommandLine::default(),
            message: None,
            quit: false,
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

    /// 確定済みの図形。まだドキュメントには入っていないので、描画だけする。
    pub fn drawing_shapes(&self) -> Vec<Shape> {
        self.draw().map(DrawState::shapes).unwrap_or_default()
    }

    /// うっすら出す候補 (直前の確定点からカーソルまで)。ドローモード中のみ。
    ///
    /// パスなら線分、矩形と楕円なら対角で決まる図形。潰れているあいだは何も返さない。
    pub fn drawing_preview(&self) -> Option<Shape> {
        let draw = self.draw()?;
        let last = draw.last()?;
        match draw.kind {
            DrawKind::Path => (last != self.cursor).then(|| {
                let mut path = BezPath::new();
                path.move_to(last);
                path.line_to(self.cursor);
                Shape::Path(path)
            }),
            kind => shape_between(kind, last, self.cursor),
        }
    }

    /// 最後の保存から変わっているか (§9)。履歴の保存した時点と現在位置を比べる。
    pub fn is_modified(&self) -> bool {
        self.history.is_modified()
    }

    /// `:q` が実行されたか。
    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// 1打鍵を処理する。
    ///
    /// コマンドラインモードだけはキーマップを引かず、文字入力としてそのまま受ける。
    pub fn feed_key(&mut self, key: Key) {
        self.message = None;

        // 録画中は打鍵をそのまま溜める。`q` で終わるので、その打鍵は溜めない。
        if self.macros.recording.is_some() && !self.is_record_toggle(key) {
            self.macros.buffer.push(key);
        }

        self.dispatch_key(key);
        // ヒントジャンプも `:move` も undo もカーソルを飛ばす。移動の経路ごとではなく
        // 打鍵の出口で一度だけ見る。
        self.follow_cursor();
    }

    /// 打鍵をモードに応じて処理する。マクロの再生もここへ流し込む。
    ///
    /// レジスタ名の待ち受けもここで見る。`@a` の中に `@b` があるような
    /// 入れ子のマクロは、再生した打鍵がこの経路を通るため。
    fn dispatch_key(&mut self, key: Key) {
        // `q` / `@` の直後はレジスタ名、ヒント表示中はラベルの入力。キーマップは引かない。
        if let Some(pending) = self.pending.take() {
            match pending {
                PendingInput::Register(awaiting) => self.take_register_name(awaiting, key),
                PendingInput::Hint(state) => self.feed_hint(state, key),
            }
            return;
        }
        if let ModeState::Command { .. } = self.state {
            self.feed_command_line(key);
            return;
        }
        let mode = self.mode();
        match self.parser.feed(key, mode) {
            Outcome::Command(command) => self.apply(command),
            // 変形中の表にない打鍵は黙って捨てず、確定の仕方を案内する。
            Outcome::Unbound if mode == Mode::Transform => {
                self.report_error(TRANSFORM_IN_PROGRESS);
            }
            _ => {}
        }
    }

    /// 録画を終える `q` かどうか。ノーマルモードでの `q` だけが終了になる。
    fn is_record_toggle(&self, key: Key) -> bool {
        self.mode() == Mode::Normal && key == Key::char('q')
    }

    /// 確定したコマンドを適用する。
    pub fn apply(&mut self, command: Command) {
        if self.mode() == Mode::Transform {
            self.apply_in_transform(command);
            return;
        }
        match command {
            Command::Move(motion) => self.move_cursor(motion),
            Command::Simple { action, count } => self.apply_simple(action, count),
            Command::Apply { operator, target } => self.apply_operator(operator, target),
        }
    }

    /// 変形中のコマンド。量の指定と確定だけを通す (§4.1)。
    ///
    /// キーマップの変形用の表がそれ以外を持たないので、普通はここに来ない。表を
    /// 差し替えられるようにしても (M10)、掴んだスナップショットが古くならないよう
    /// ここで止める (§9)。
    fn apply_in_transform(&mut self, command: Command) {
        match command {
            // モーションはカーソル移動ではなく変形量の指定になる。
            Command::Move(motion) => self.adjust_transform(motion),
            Command::Simple {
                action: SimpleAction::ScaleUniform { grow },
                count,
            } => self.adjust_scale_uniform(if grow { 1.0 } else { -1.0 }, count),
            Command::Simple {
                action: SimpleAction::ConfirmTransform,
                ..
            } => self.confirm_transform(),
            _ => self.report_error(TRANSFORM_IN_PROGRESS),
        }
    }

    fn apply_simple(&mut self, action: SimpleAction, count: u32) {
        match action {
            SimpleAction::EnterMode(Mode::Draw) => self.start_path(),
            SimpleAction::EnterMode(Mode::Command) => self.open_command_line(),
            SimpleAction::EnterMode(_) => {}
            SimpleAction::PlaceVertex => self.place_vertex(),
            SimpleAction::UndoVertex => self.undo_vertex(),
            SimpleAction::FinishPath => self.finish_path(),
            SimpleAction::FinishAndContinue => self.finish_and_continue(),
            SimpleAction::SetDrawKind(kind) => self.set_draw_kind(kind),
            SimpleAction::Undo => self.undo(),
            SimpleAction::Redo => self.redo(),
            // ドキュメントを変える単発の編集は `.` の対象になる (§4.1)。
            SimpleAction::DeleteUnderCursor => {
                if self.delete_under_cursor() {
                    self.remember_edit(RepeatableEdit::Simple(action));
                }
            }
            SimpleAction::Paste(handle) => {
                self.remember_edit(RepeatableEdit::Simple(action));
                self.paste(handle);
            }
            SimpleAction::VisualTouch => self.start_visual(VisualKind::Touch),
            SimpleAction::VisualBlock => self.start_visual(VisualKind::Block),
            // ESC で捨てた選択も `gv` で戻せる (vim と同じ)。
            SimpleAction::CancelVisual => self.consume_selection(),
            SimpleAction::RestoreSelection => self.restore_selection(),
            SimpleAction::Toggle(display) => match display {
                Display::Ruler => self.relative_ruler = !self.relative_ruler,
                Display::Grid => self.show_grid = !self.show_grid,
            },
            SimpleAction::View(action) => self.apply_view(action, count),
            SimpleAction::Jump(direction) => self.jump_history(direction, count),
            SimpleAction::Transform(verb) => {
                self.start_transform(verb);
            }
            SimpleAction::Repeat => self.repeat_last_edit(),
            SimpleAction::Hint => self.start_hint(),
            SimpleAction::MacroRecord => self.toggle_macro_record(),
            SimpleAction::MacroPlay => {
                self.pending = Some(PendingInput::Register(AwaitingRegister::Play { count }));
            }
            // 変形中だけ意味を持つ。変形用の表にしか無いので、ここには来ない。
            SimpleAction::ScaleUniform { .. } | SimpleAction::ConfirmTransform => {}
        }
    }

    // --- ビジュアルモード (§4.3) ---

    /// 選択中のオブジェクトの ID。描画とステータス表示に使う。
    ///
    /// 選択集合はビジュアルの中にしか無いので、それ以外では空。
    pub fn selection(&self) -> &[ObjectId] {
        self.visual().map_or(&[], |visual| &visual.selection)
    }

    /// `<C-v>` の選択矩形。描画に使う。
    pub fn visual_rect(&self) -> Option<Rect> {
        let visual = self.visual()?;
        (visual.kind == VisualKind::Block).then(|| Rect::from_points(visual.anchor, self.cursor))
    }

    /// `v` で通ってきた軌跡。描画に使う (§6)。
    pub fn visual_trail(&self) -> &[Point] {
        match self.visual() {
            Some(visual) if visual.kind == VisualKind::Touch => &visual.trail,
            _ => &[],
        }
    }

    /// `v` / `<C-v>` — ビジュアルモードに入る。
    fn start_visual(&mut self, kind: VisualKind) {
        self.state = ModeState::Visual(VisualState {
            kind,
            selection: Vec::new(),
            anchor: self.cursor,
            trail: vec![self.cursor],
        });
        if kind == VisualKind::Touch {
            // 押した時点でカーソル直下にあるものは選択に入る (§4.3)。
            self.extend_selection_along(&[self.cursor]);
        }
    }

    /// 経路が掠めたオブジェクトを選択に加える。`<C-v>` では矩形から選び直す。
    fn extend_selection_along(&mut self, path: &[Point]) {
        let Some(visual) = self.visual_mut() else {
            return;
        };
        let (kind, anchor) = (visual.kind, visual.anchor);
        let found: Vec<ObjectId> = match kind {
            VisualKind::Touch => {
                let mut from = self.cursor;
                let mut found = Vec::new();
                for &to in path {
                    found.extend(self.objects_along(from, to));
                    from = to;
                }
                found
                    .into_iter()
                    .filter_map(|z| self.document.object_at_z(z).map(|object| object.id))
                    .collect()
            }
            VisualKind::Block => {
                // 矩形は動かすたびに引き直すので、選択も毎回作り直す。
                let cursor = path.last().copied().unwrap_or(self.cursor);
                let rect = Rect::from_points(anchor, cursor);
                self.document
                    .objects_in_z_order()
                    .filter(|object| object.is_within(rect))
                    .map(|object| object.id)
                    .collect()
            }
        };
        let Some(visual) = self.visual_mut() else {
            return;
        };
        match kind {
            VisualKind::Touch => {
                // 動かなかった打鍵で同じ点を重ねない。
                for &point in path {
                    if visual.trail.last() != Some(&point) {
                        visual.trail.push(point);
                    }
                }
                for id in found {
                    if !visual.selection.contains(&id) {
                        visual.selection.push(id);
                    }
                }
            }
            VisualKind::Block => visual.selection = found,
        }
    }

    /// ビジュアル (とそこから入ったコマンドライン) を終えてノーマルへ戻り、選択を消費する。
    ///
    /// 消費した選択は `gv` で戻せるように控える (§4.3)。ノーマルから入ったコマンド
    /// ラインもここでノーマルへ戻る。作図中と変形中には何もしない。
    fn consume_selection(&mut self) {
        let selection = match std::mem::replace(&mut self.state, ModeState::Normal) {
            ModeState::Visual(visual)
            | ModeState::Command {
                return_to: CommandReturn::Visual(visual),
            } => visual.selection,
            ModeState::Normal
            | ModeState::Command {
                return_to: CommandReturn::Normal,
            } => return,
            other => {
                self.state = other;
                return;
            }
        };
        if !selection.is_empty() {
            self.last_selection = selection;
        }
    }

    /// `gv` — 直前の選択を復元してビジュアルモードへ戻る (§4.3)。
    fn restore_selection(&mut self) {
        // ドキュメントから消えたオブジェクトは復元しない。
        let restored: Vec<ObjectId> = self
            .last_selection
            .iter()
            .copied()
            .filter(|&id| self.document.object_by_id(id).is_some())
            .collect();
        if restored.is_empty() {
            self.report_error("no previous selection");
            return;
        }
        // 選択を積み上げる側の状態で戻す。矩形選択はアンカーが失われているため。
        self.state = ModeState::Visual(VisualState {
            kind: VisualKind::Touch,
            selection: restored,
            anchor: self.cursor,
            trail: vec![self.cursor],
        });
    }

    // --- オブジェクトを対象に取る操作 (§3.2, §4.1) ---

    /// カーソル直下と判定する許容半径。現在のグリッド幅1つぶん (§9)。
    ///
    /// カーソルは常にグリッド交点にあるので、隣の交点まで届かない範囲に限っている。
    /// これより広くすると、隣の交点に乗っているつもりの線まで拾ってしまう。
    ///
    /// 既定値の固定ではなく現在の幅に追従させるのは、`w` の着地点が代表点をグリッドへ
    /// 丸めた位置であり、その丸めのずれが最大で交点間隔の半対角になるため。固定にすると
    /// `:set` でグリッドを広げたとたん、着地した先で対象を掴めなくなる。
    pub fn hit_radius(&self) -> f64 {
        self.grid
    }

    /// カーソル直下のオブジェクト。複数あればカーソルに近いほう、
    /// 同距離なら z順で上のものを採る。
    fn object_under_cursor(&self) -> Option<ZIndex> {
        let radius = self.hit_radius();
        let mut best: Option<(ZIndex, f64)> = None;
        for (z, object) in self.document.objects_in_z_order().enumerate() {
            // まず外接矩形で粗く判定し、通ったものだけ正確に測る。輪郭までの距離は
            // 図形をパスへ均してから測るので、遠くのオブジェクトまで律儀に計算すると
            // 打鍵ごとに効いてくる。
            if !bounds_near(object.bounding_box(), point_bounds(self.cursor), radius) {
                continue;
            }
            let distance = object.distance_to(self.cursor);
            if distance > radius {
                continue;
            }
            // `<=` にしてあるので、同距離なら後ろ (z順で上) が勝つ。
            if best.is_none_or(|(_, best_distance)| distance <= best_distance) {
                best = Some((z, distance));
            }
        }
        best.map(|(z, _)| z)
    }

    /// `w` / `b` を1つぶん進めた先。`from` は起点となるオブジェクト (無ければ `None`)。
    fn step_object(&self, from: Option<ZIndex>, forward: bool) -> Option<ZIndex> {
        let len = self.document.object_count();
        if len == 0 {
            return None;
        }
        let next = if forward {
            from.map_or(0, |z| z + 1).min(len - 1)
        } else {
            from.unwrap_or(len).saturating_sub(1)
        };
        (Some(next) != from).then_some(next)
    }

    /// モーションが辿る経路。カーソルからの中継点を順に並べる。
    ///
    /// 位置モーションは行き先1点だけ。`w` / `b` はカウントぶん1つずつ辿るので、
    /// 中間のオブジェクトも経路に載る。通過ルール (§4.1) はこの経路を線分の列とみなす。
    fn motion_path(&self, motion: Motion) -> Vec<Point> {
        let step = |count: u32| f64::from(count) * self.grid;
        let canvas = self.document.canvas;
        let from = self.cursor;
        let single = |point: Point| vec![self.clamp_to_grid(point)];
        match motion {
            Motion::Left(n) => single(Point::new(from.x - step(n), from.y)),
            Motion::Right(n) => single(Point::new(from.x + step(n), from.y)),
            Motion::Up(n) => single(Point::new(from.x, from.y - step(n))),
            Motion::Down(n) => single(Point::new(from.x, from.y + step(n))),
            // 縦の端は x を、横の端は y を保つ。4つで軸対称の組になる。
            // キャンバスの角へは `gg0` / `G$` のように2つ重ねて届く。
            Motion::ColumnStart => single(Point::new(from.x, 0.0)),
            Motion::ColumnEnd => single(Point::new(from.x, canvas.height)),
            Motion::LineStart => single(Point::new(0.0, from.y)),
            Motion::LineEnd => single(Point::new(canvas.width, from.y)),
            // 画面に対する移動 (§4.1)。キャンバスではなく見えている範囲で決まるので、
            // ズームしていなければ `gg` / `G` と同じ所に着く。
            Motion::ScreenTop => single(Point::new(from.x, self.view.visible().y0)),
            Motion::ScreenMiddleRow => single(Point::new(from.x, self.view.visible().center().y)),
            Motion::ScreenBottom => single(Point::new(from.x, self.view.visible().y1)),
            Motion::ScreenLeft => single(Point::new(self.view.visible().x0, from.y)),
            Motion::ScreenMiddleColumn => {
                single(Point::new(self.view.visible().center().x, from.y))
            }
            Motion::ScreenRight => single(Point::new(self.view.visible().x1, from.y)),
            Motion::NextObject(count) | Motion::PrevObject(count) => {
                let forward = matches!(motion, Motion::NextObject(_));
                let mut points = Vec::new();
                let mut at = self.object_under_cursor();
                for _ in 0..count.max(1) {
                    let Some(z) = self.step_object(at, forward) else {
                        break;
                    };
                    let Some(object) = self.document.object_at_z(z) else {
                        break;
                    };
                    points.push(self.clamp_to_canvas(object.anchor()));
                    at = Some(z);
                }
                points
            }
        }
    }

    /// 線分が掠めたオブジェクト (§4.1 の通過ルール)。
    fn objects_along(&self, from: Point, to: Point) -> Vec<ZIndex> {
        let line = Line::new(from, to);
        let radius = self.hit_radius();
        let span = Rect::from_points(from, to);
        self.document
            .objects_in_z_order()
            .enumerate()
            .filter(|(_, object)| {
                bounds_near(object.bounding_box(), span, radius)
                    && object.distance_to_line(line) <= radius
            })
            .map(|(z, _)| z)
            .collect()
    }

    /// オペレータがモーションで指す対象 (§4.1 の通過ルール)。
    ///
    /// カーソルが辿る経路を線分の列とみなし、掠めたオブジェクトすべてを対象にする。
    /// `v` + 同じモーション + オペレータ と同じ結果になる。
    fn motion_targets(&self, motion: Motion) -> Vec<ZIndex> {
        let mut found = Vec::new();
        let mut from = self.cursor;
        for to in self.motion_path(motion) {
            for z in self.objects_along(from, to) {
                if !found.contains(&z) {
                    found.push(z);
                }
            }
            from = to;
        }
        found
    }

    /// オペレータの目的語を z順の位置で返す。見つからなければエラーの文言。
    ///
    /// 結果は z順に整えて返す。ヤンクした並びがそのままレジスタの並びになるため。
    fn resolve_target(&self, target: Target) -> Result<Vec<ZIndex>, &'static str> {
        match target {
            Target::Motion(motion) => {
                let mut targets = self.motion_targets(motion);
                if targets.is_empty() {
                    return Err("no object along the motion");
                }
                targets.sort_unstable();
                targets.dedup();
                Ok(targets)
            }
            Target::Implicit => self.resolve(TargetPolicy::Implicit),
        }
    }

    /// 操作が宣言した決め方で対象を求める (§3.2)。見つからなければエラーの文言。
    fn resolve(&self, policy: TargetPolicy) -> Result<Vec<ZIndex>, &'static str> {
        let selection = match (policy, self.visual()) {
            (TargetPolicy::Implicit, Some(visual)) => Some(&visual.selection),
            _ => None,
        };
        let mut targets: Vec<ZIndex> = match selection {
            // 選択が空でもカーソル直下には落ちない。`<C-v>` で何も囲まずに `d` を
            // 押して、カーソル直下が消えてしまわないように (§9)。
            Some(selection) => selection
                .iter()
                .filter_map(|&id| self.document.z_of(id))
                .collect(),
            None => self.object_under_cursor().into_iter().collect(),
        };
        if targets.is_empty() {
            return Err(match selection {
                Some(_) => "nothing selected",
                None => "no object under the cursor",
            });
        }
        targets.sort_unstable();
        targets.dedup();
        Ok(targets)
    }

    /// 対象を求め、無ければエラーを出して `None` を返す。
    fn require(&mut self, policy: TargetPolicy) -> Option<Vec<ZIndex>> {
        match self.resolve(policy) {
            Ok(targets) => Some(targets),
            Err(error) => {
                self.report_error(error);
                None
            }
        }
    }

    /// オペレータを実行する。対象が無ければエラーにし、選択もモードもそのまま残す。
    fn apply_operator(&mut self, operator: Operator, target: Target) {
        let targets = match self.resolve_target(target) {
            Ok(targets) => targets,
            Err(error) => {
                self.report_error(error);
                return;
            }
        };
        // 対象が決まった時点で選択は役目を終える。vim と同じく、オペレータの実行で
        // 選択は消費され、ノーマルへ戻る。選び直しは `gv` で復元する (§4.3)。
        self.consume_selection();
        match operator {
            Operator::Delete => {
                // ヤンクはドキュメントを変えないので `.` の対象にしない (vim と同じ)。
                self.remember_edit(RepeatableEdit::Operator { operator, target });
                self.delete_at(&targets);
            }
            Operator::Yank => self.yank_at(&targets),
        }
    }

    fn placements_at(&self, targets: &[ZIndex]) -> Vec<Placement> {
        targets
            .iter()
            .filter_map(|&z| self.document.placement_at_z(z))
            .collect()
    }

    fn delete_at(&mut self, targets: &[ZIndex]) {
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
    fn yank_at(&mut self, targets: &[ZIndex]) {
        let objects: Vec<Object> = targets
            .iter()
            .filter_map(|&z| self.document.object_at_z(z).cloned())
            .collect();
        if objects.is_empty() {
            return;
        }
        self.report_info(format!("yanked {} object(s)", objects.len()));
        self.register = Some(Register {
            objects,
            origin: self.cursor,
        });
    }

    /// `x` — カーソル直下のオブジェクトを削除する (`d` の短縮 / §4.1)。消したら true。
    fn delete_under_cursor(&mut self) -> bool {
        let Some(targets) = self.require(TargetPolicy::UnderCursor) else {
            return false;
        };
        self.delete_at(&targets);
        true
    }

    /// `p` / `P` — レジスタの中身を貼る。
    ///
    /// どちらも「持ち手」をカーソルに合わせて貼り、違うのは持ち手の選び方だけ (§4.1)。
    /// 複数オブジェクトの相対配置はどちらでも保たれる。
    /// 貼ったものは新しい ID を振った別オブジェクトになる。
    fn paste(&mut self, handle: PasteHandle) {
        let Some(register) = self.register.clone() else {
            self.report_error("register is empty");
            return;
        };
        let handle_point = match handle {
            PasteHandle::YankOrigin => register.origin,
            // 先頭は z順で最初のオブジェクト。レジスタは z順で詰めてある。
            PasteHandle::Anchor => match register.objects.first() {
                Some(object) => object.anchor(),
                None => return,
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
    }

    // --- 変形 (§4.1 の `m` `s` `r` `S` `R`) ---

    /// 変形中なら、いまの量を示すラベル。ステータスラインに出す。
    pub fn transform_label(&self) -> Option<String> {
        self.transform().map(PendingTransform::label)
    }

    /// 作図中に、次に確定するものの種類と候補の大きさをステータスラインへ出す (§6)。
    pub fn draw_label(&self) -> Option<String> {
        let draw = self.draw()?;
        let last = draw.last()?;
        let offset = self.cursor - last;
        Some(format!(
            "{} {}x{}",
            draw.kind.label(),
            offset.x.abs().round() as i64,
            offset.y.abs().round() as i64
        ))
    }

    /// `m` `s` `r` `S` `R` — 暗黙の対象 (§3.2) を掴んで変形を始める。始められたら true。
    ///
    /// オペレータと違って目的語を待たないので、`s10+` のように押した直後から
    /// 量を指定できる (§4.1)。対象が無ければエラーにし、モードも選択もそのまま残す。
    fn start_transform(&mut self, verb: TransformVerb) -> bool {
        let Some(targets) = self.require(TargetPolicy::Implicit) else {
            return false;
        };
        let originals: Vec<Object> = targets
            .iter()
            .filter_map(|&z| self.document.object_at_z(z).cloned())
            .collect();
        self.consume_selection();
        // 大文字は対象自身の中心、小文字はカーソルを基準点にする (§4.1)。
        let pivot = if verb.pivots_at_center() {
            let bounds = originals
                .iter()
                .map(Object::bounding_box)
                .reduce(|a, b| a.union(b))
                .unwrap_or_default();
            Point::new((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0)
        } else {
            self.cursor
        };
        self.state = ModeState::Transform(PendingTransform {
            verb,
            pivot,
            previews: originals.clone(),
            originals,
            origin_cursor: self.cursor,
            delta: Vec2::ZERO,
            scale: Vec2::new(1.0, 1.0),
            angle: 0.0,
        });
        true
    }

    /// 変形中のモーション入力。量の指定になり、カーソルは (`m` を除いて) 動かない。
    fn adjust_transform(&mut self, motion: Motion) {
        let grid = self.grid;
        let Some(pending) = self.transform_mut() else {
            return;
        };
        // 変形量は「1押し=1単位、カウントで倍数」。移動のカウントと同じ文法 (§5)。
        let (dx, dy, count) = match motion {
            Motion::Left(n) => (-1.0, 0.0, n),
            Motion::Right(n) => (1.0, 0.0, n),
            Motion::Up(n) => (0.0, -1.0, n),
            Motion::Down(n) => (0.0, 1.0, n),
            // 位置を飛ばすモーションは変形量にならない。
            _ => return,
        };
        let count = f64::from(count.max(1));
        match pending.verb {
            TransformVerb::Move => pending.delta += Vec2::new(dx, dy) * count * grid,
            TransformVerb::Scale | TransformVerb::ScaleAtCenter => {
                // hjkl は軸別。1押し 1%。
                pending.scale.x = (pending.scale.x + dx * count / 100.0).max(MIN_SCALE);
                pending.scale.y = (pending.scale.y + dy * count / 100.0).max(MIN_SCALE);
            }
            // h/l で±。1押し 1度。上下は回転に使わない。
            TransformVerb::Rotate | TransformVerb::RotateAtCenter => pending.angle += dx * count,
        }
        self.refresh_transform_preview();
    }

    /// `+` / `-` — スケールを縦横まとめて増減する。
    fn adjust_scale_uniform(&mut self, sign: f64, count: u32) {
        let Some(pending) = self.transform_mut() else {
            return;
        };
        if !matches!(
            pending.verb,
            TransformVerb::Scale | TransformVerb::ScaleAtCenter
        ) {
            return;
        }
        let amount = sign * f64::from(count.max(1)) / 100.0;
        pending.scale.x = (pending.scale.x + amount).max(MIN_SCALE);
        pending.scale.y = (pending.scale.y + amount).max(MIN_SCALE);
        self.refresh_transform_preview();
    }

    /// プレビューを作り直す。変形前の姿に、いまの変換を掛け直す。
    ///
    /// ドキュメントには触らない。描画は [`Editor::visible_objects`] から引く。
    fn refresh_transform_preview(&mut self) {
        let Some(pending) = self.transform_mut() else {
            return;
        };
        pending.previews = pending.transformed();
        // `m` は「掴んで運ぶ」ので、対象と一緒にカーソルも動く (§9)。
        if pending.verb == TransformVerb::Move {
            let to = pending.origin_cursor + pending.delta;
            self.cursor = self.clamp_to_grid(to);
        }
    }

    /// `ESC` / `Enter` — 変形を確定して履歴に積む。
    ///
    /// 変形前と変形後のスナップショットをそのまま差し替えとして積む。undo は変形前の
    /// 姿を書き戻すだけなので、逆行列を使わずに必ず元へ戻る (§9)。
    fn confirm_transform(&mut self) {
        let pending = match std::mem::replace(&mut self.state, ModeState::Normal) {
            ModeState::Transform(pending) => pending,
            other => {
                self.state = other;
                return;
            }
        };
        if pending.affine() == Affine::IDENTITY {
            return;
        }
        self.remember_edit(RepeatableEdit::Transform {
            verb: pending.verb,
            delta: pending.delta,
            scale: pending.scale,
            angle: pending.angle,
        });
        // プレビューは描画用なので使わず、いまの量から作り直す。`:move` のように
        // 量を直接書き込んで確定する経路はプレビューを通らない。
        let after = pending.transformed();
        self.history.push(
            EditCommand::new(CommandKind::Replace {
                before: pending.originals,
                after,
            }),
            &mut self.document,
        );
    }

    /// 描画するオブジェクトを z順に並べたもの。
    ///
    /// 変形中は、対象をドキュメントの姿ではなくプレビューの姿で返す。ドキュメントは
    /// 確定するまで変形前のまま (§9)。
    pub fn visible_objects(&self) -> impl Iterator<Item = &Object> {
        let previews: &[Object] = self
            .transform()
            .map_or(&[], |pending| pending.previews.as_slice());
        self.document.objects_in_z_order().map(move |object| {
            previews
                .iter()
                .find(|preview| preview.id == object.id)
                .unwrap_or(object)
        })
    }

    // --- ヒントジャンプ (§4.1 の `f`) ---

    /// 表示中のヒント。描画に使う。
    pub fn hints(&self) -> Option<&HintState> {
        match &self.pending {
            Some(PendingInput::Hint(state)) => Some(state),
            _ => None,
        }
    }

    /// `f` — オブジェクトへのヒントジャンプ。
    ///
    /// グリッド交点は対象にしない。規則的に並んでいるので、相対目盛りを見て
    /// `15j` のように数えて動けば足りる (§9)。
    fn start_hint(&mut self) {
        let objects: Vec<(ObjectId, Point)> = self
            .document
            .objects_in_z_order()
            .map(|object| (object.id, object.anchor()))
            .collect();
        if objects.is_empty() {
            self.report_error("no objects to jump to");
            return;
        }
        let hints = hint::labels(objects.len())
            .into_iter()
            .zip(objects)
            .map(|(label, (id, at))| Hint {
                label,
                at,
                target: id,
            })
            .collect();
        self.pending = Some(PendingInput::Hint(HintState::new(hints)));
    }

    /// ヒント表示中の打鍵。ラベルの入力として扱う。
    ///
    /// 呼ばれた時点でヒントは入力待ちから外してある。続きを待つときだけ戻す。
    fn feed_hint(&mut self, mut state: HintState, key: Key) {
        // ESC でヒントを取り消す。ラベルにならない打鍵も同じ。
        if key.code == KeyCode::Esc && !key.ctrl {
            return;
        }
        let Some(c) = key.label_char() else {
            return;
        };
        match state.feed(c) {
            HintOutcome::Pending => self.pending = Some(PendingInput::Hint(state)),
            HintOutcome::NoMatch => self.report_error("no such hint"),
            HintOutcome::Chosen(id) => self.take_hint(id),
        }
    }

    /// 選ばれたオブジェクトへ移る。
    ///
    /// ビジュアルモードでは選択への個別追加になる (§4.3)。
    fn take_hint(&mut self, id: ObjectId) {
        if let Some(visual) = self.visual_mut() {
            if !visual.selection.contains(&id) {
                visual.selection.push(id);
            }
            return;
        }
        if let Some(anchor) = self.document.object_by_id(id).map(Object::anchor) {
            // ヒントは画面の端から端まで飛ぶので、モーション以上に戻りたくなる (§4.1)。
            self.jumps.record(self.cursor);
            self.cursor = self.clamp_to_canvas(anchor);
        }
    }

    // --- マクロ (§4.1) ---

    /// 録画中のレジスタ名。ステータスラインに出す (§6)。
    pub fn recording_register(&self) -> Option<char> {
        self.macros.recording
    }

    /// `q` — 録画中なら終了、そうでなければレジスタ名の入力を待つ。
    fn toggle_macro_record(&mut self) {
        match self.macros.recording.take() {
            Some(register) => {
                let keys = std::mem::take(&mut self.macros.buffer);
                self.macros.registers.insert(register, keys);
                self.report_info(format!("recorded @{register}"));
            }
            None => self.pending = Some(PendingInput::Register(AwaitingRegister::Record)),
        }
    }

    /// レジスタ名の打鍵を受け取る。
    fn take_register_name(&mut self, awaiting: AwaitingRegister, key: Key) {
        let Some(register) = key.register_name() else {
            self.report_error("register must be a letter or digit");
            return;
        };
        match awaiting {
            AwaitingRegister::Record => {
                self.macros.recording = Some(register);
                self.macros.buffer.clear();
            }
            AwaitingRegister::Play { count } => self.play_macro(register, count),
        }
    }

    /// `@<reg>` — 記録した打鍵を流し直す。`<count>@<reg>` なら回数ぶん繰り返す。
    fn play_macro(&mut self, register: char, count: u32) {
        let Some(keys) = self.macros.registers.get(&register).cloned() else {
            self.report_error(format!("register @{register} is empty"));
            return;
        };
        if self.macros.depth >= MACRO_MAX_DEPTH {
            self.report_error("macro nested too deeply");
            return;
        }
        // 再生ぜんたいで1つの undo 単位にする (§3.1)。中で何個の編集が起きても
        // `u` 一回で丸ごと戻る。入れ子の `@` は外側のグループに吸収される。
        self.history.begin_group();
        self.macros.depth += 1;
        for _ in 0..count.max(1) {
            for key in &keys {
                self.dispatch_key(*key);
            }
        }
        self.macros.depth -= 1;
        self.history.end_group();
    }

    // --- ドットリピート (§4.1) ---

    /// 直前の編集として覚える。`.` の再生中は上書きしない。
    fn remember_edit(&mut self, edit: RepeatableEdit) {
        if !self.repeating {
            self.last_edit = Some(edit);
        }
    }

    /// `.` — 直前の編集を、いまのカーソル位置/選択に対して繰り返す。
    fn repeat_last_edit(&mut self) {
        let Some(edit) = self.last_edit.clone() else {
            self.report_error("nothing to repeat");
            return;
        };
        self.repeating = true;
        match edit {
            RepeatableEdit::Operator { operator, target } => {
                self.apply_operator(operator, target);
            }
            RepeatableEdit::Simple(action) => self.apply_simple(action, 1),
            RepeatableEdit::Transform {
                verb,
                delta,
                scale,
                angle,
            } => {
                self.start_transform(verb);
                if let Some(pending) = self.transform_mut() {
                    pending.delta = delta;
                    pending.scale = scale;
                    pending.angle = angle;
                    self.refresh_transform_preview();
                    self.confirm_transform();
                }
            }
        }
        self.repeating = false;
    }

    // --- undo / redo (§3.1) ---

    fn undo(&mut self) {
        if !self.history.undo(&mut self.document) {
            self.report_info("already at oldest change");
        }
    }

    fn redo(&mut self) {
        if !self.history.redo(&mut self.document) {
            self.report_info("already at newest change");
        }
    }

    // --- ドローモード (§4.2) ---

    /// `i` — カーソル位置を最初の確定点として描き始める。
    fn start_path(&mut self) {
        self.state = ModeState::Draw(DrawState::new(self.cursor));
    }

    /// `P` `R` `E` — 次に確定するものの種類を変える。点は置かない。
    fn set_draw_kind(&mut self, kind: DrawKind) {
        if let Some(draw) = self.draw_mut() {
            draw.kind = kind;
        }
    }

    /// `Space` — いまの候補を確定する。
    ///
    /// パスなら線が伸び、矩形や楕円ならそこで区切られて次の始点になる。潰れた候補
    /// (カーソルが直前の確定点と重なる、あるいは矩形の幅か高さが 0) は確定しない。
    fn place_vertex(&mut self) {
        let cursor = self.cursor;
        let Some(draw) = self.draw_mut() else {
            return;
        };
        let Some(last) = draw.last() else {
            // 始点まで消したあとの打ち直し。ここが新しい始点になる。
            draw.points.push(cursor);
            return;
        };
        let acceptable = match draw.kind {
            DrawKind::Path => last != cursor,
            // 対角で決まる図形は、どちらかの辺が 0 だと形にならない。
            _ => (last.x - cursor.x).abs() > 0.0 && (last.y - cursor.y).abs() > 0.0,
        };
        if !acceptable {
            return;
        }
        draw.steps.push(draw.kind);
        draw.points.push(cursor);
    }

    /// `Backspace` — 直前の確定を取り消す。カーソルは動かさない。
    ///
    /// 種類によらず「直前の `Space` を無かったことにする」で揃えている。パスなら
    /// 頂点が1つ消え、矩形や楕円なら直前に確定した図形が消えてその前の確定点へ戻る。
    /// 種類の切り替えは対象にしない。戻したければ `P` を押す。
    fn undo_vertex(&mut self) {
        let Some(draw) = self.draw_mut() else {
            return;
        };
        draw.points.pop();
        draw.steps.pop();
    }

    /// 確定済みのぶんをドキュメントへ入れる。
    ///
    /// 一度の区切りで複数の図形ができるので、まとめて1つの undo 単位にする。
    /// 作図を終える。ドローモードでなければ `None`。モードはノーマルになる。
    fn take_draw(&mut self) -> Option<DrawState> {
        match std::mem::replace(&mut self.state, ModeState::Normal) {
            ModeState::Draw(draw) => Some(draw),
            other => {
                self.state = other;
                None
            }
        }
    }

    fn commit_path(&mut self, draw: DrawState) {
        let shapes = draw.shapes();
        if shapes.is_empty() {
            return;
        }
        // `append_placement` はドキュメントを変えないので、まとめて作ると全部が同じ
        // 位置を指してしまう。並べる順に添字を振り直す。
        let placements: Vec<Placement> = shapes
            .into_iter()
            .enumerate()
            .map(|(i, shape)| {
                let object = self.document.new_object(shape, self.default_style);
                let mut placement = self.document.append_placement(object);
                placement.index += i;
                placement
            })
            .collect();
        self.history.push(
            EditCommand::new(CommandKind::Insert(placements)),
            &mut self.document,
        );
    }

    /// `ESC` — 確定してノーマルモードへ戻る。未確定の候補は破棄する。
    fn finish_path(&mut self) {
        if let Some(draw) = self.take_draw() {
            self.commit_path(draw);
        }
    }

    /// `Enter` — ここで区切る。候補を捨て、カーソル位置を新しい確定点にする。
    ///
    /// 種類は引き継ぐ。矩形を並べて描いている途中で離れた位置へ移りたい場合に、
    /// 種類まで戻ると押し直しが要るため。
    fn finish_and_continue(&mut self) {
        let Some(draw) = self.take_draw() else {
            return;
        };
        let kind = draw.kind;
        self.commit_path(draw);
        self.start_path();
        self.set_draw_kind(kind);
    }

    // --- コマンドラインモード (§4.4) ---

    /// `:` — コマンドラインに入る。ノーマルとビジュアルからだけ入れる。
    ///
    /// ビジュアルからなら選択集合を持ったまま入る。実行すると `:fill` などの対象に
    /// なって消費され、`ESC` で抜ければ選択を保ってビジュアルへ戻る (§4.3)。
    fn open_command_line(&mut self) {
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
    fn leave_command_line(&mut self) {
        if let ModeState::Command { return_to } =
            std::mem::replace(&mut self.state, ModeState::Normal)
        {
            self.state = match return_to {
                CommandReturn::Normal => ModeState::Normal,
                CommandReturn::Visual(visual) => ModeState::Visual(visual),
            };
        }
    }

    fn feed_command_line(&mut self, key: Key) {
        match (key.code, key.ctrl) {
            (KeyCode::Esc, _) => {
                self.command_line.clear();
                self.leave_command_line();
            }
            (KeyCode::Enter, _) => {
                let line = self.command_line.take();
                self.execute(&line);
                // まだコマンドラインにいるなら、実行したコマンドはモードを変えなかった。
                // 成功なら選択を消費してノーマルへ (vim と同じく、`:` の実行でビジュアルは
                // 終わる)。失敗なら入る前へ戻し、選択を保ったまま打ち直せるようにする。
                if let ModeState::Command { .. } = self.state {
                    if self.message.as_ref().is_some_and(|m| m.is_error) {
                        self.leave_command_line();
                    } else {
                        self.consume_selection();
                    }
                }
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
            (KeyCode::Tab, _) => self.command_line.complete(true, &cmdline::read_dir),
            (KeyCode::BackTab, _) => self.command_line.complete(false, &cmdline::read_dir),
            (KeyCode::Char(c), false) => self.command_line.push(c),
            _ => {}
        }
    }

    /// コマンドラインの内容を実行する。
    ///
    /// 対応するコマンドは §4.4 の表のとおり。
    fn execute(&mut self, line: &str) {
        let line = line.trim();
        let (name, argument) = match line.split_once(char::is_whitespace) {
            Some((name, rest)) => (name, Some(rest.trim())),
            None => (line, None),
        };
        match name {
            "" => {}
            "w" => {
                self.write(argument);
            }
            "q" => self.request_quit(false),
            "q!" => self.request_quit(true),
            "wq" | "x" => {
                if self.write(argument) {
                    self.quit = true;
                }
            }
            "e" => self.edit_file(argument, false),
            "e!" => self.edit_file(argument, true),
            "enew" => self.new_document(false),
            "enew!" => self.new_document(true),
            "set" => self.set_option(argument),
            "fill" => self.set_fill(argument),
            "stroke" => self.set_stroke(argument),
            "resize" => self.resize_canvas(argument),
            "move" => self.command_transform(TransformVerb::Move, argument),
            "scale" => self.command_transform(TransformVerb::ScaleAtCenter, argument),
            "rotate" => self.command_transform(TransformVerb::RotateAtCenter, argument),
            _ => self.report_error(format!("unknown command: {name}")),
        }
    }

    /// 書き出しに成功したら true。
    fn write(&mut self, argument: Option<&str>) -> bool {
        let path = match argument.filter(|a| !a.is_empty()) {
            Some(argument) => PathBuf::from(argument),
            None => match &self.document.file {
                Some(path) => path.clone(),
                None => {
                    self.report_error("no file name: use :w <file.svg>");
                    return false;
                }
            },
        };
        match svg::write_file(&self.document, &path) {
            Ok(()) => {
                self.report_info(format!("written: {}", path.display()));
                self.document.file = Some(path);
                self.history.mark_saved();
                true
            }
            Err(error) => {
                self.report_error(format!("write failed: {error}"));
                false
            }
        }
    }

    /// `:set` — エディタの設定 (§4.4)。ペン (以後に描くもののスタイル) もここ。
    ///
    /// ドキュメントの編集ではないので履歴には積まない (vim の `:set` も undo できない)。
    fn set_option(&mut self, argument: Option<&str>) {
        const USAGE: &str = "usage: :set gridwidth=N | fill=#RRGGBB|none | stroke=#RRGGBB \
                             | strokewidth=N | [no]grid[!] | [no]ruler[!]";
        let Some(argument) = argument.map(str::trim).filter(|a| !a.is_empty()) else {
            self.report_error(USAGE);
            return;
        };
        // 値を取る設定。真偽の設定と名前が衝突しないよう、幅は `gridwidth` と呼ぶ。
        if let Some((name, value)) = argument.split_once('=') {
            match name.trim() {
                "gridwidth" => match value.trim().parse::<f64>() {
                    Ok(width) if width > 0.0 => {
                        self.grid = width;
                        // 新しい格子の交点へ吸着し直す。
                        self.cursor = self.clamp_to_grid(self.cursor);
                    }
                    _ => self.report_error("gridwidth must be a positive number"),
                },
                // ペン。既にあるオブジェクトは変えない。それは `:fill` `:stroke` の役目 (§9)。
                "fill" => match parse_fill(value) {
                    Some(fill) => self.default_style.fill = fill,
                    None => self.report_error(format!("bad color: {}", value.trim())),
                },
                "stroke" => match parse_color(value) {
                    Some(color) => self.default_style.stroke = color,
                    None => self.report_error(format!("bad color: {}", value.trim())),
                },
                "strokewidth" => match value.trim().parse::<f64>() {
                    Ok(width) if width > 0.0 => self.default_style.stroke_width = width,
                    _ => self.report_error("strokewidth must be a positive number"),
                },
                other => self.report_error(format!("unknown option: {other}")),
            }
            return;
        }
        // 真偽の設定。`opt` / `noopt` / `opt!` の3つの形を受ける (vim と同じ)。
        let (name, action) = match argument.strip_suffix('!') {
            Some(name) => (name, BoolOption::Toggle),
            None => match argument.strip_prefix("no") {
                Some(name) => (name, BoolOption::Off),
                None => (argument, BoolOption::On),
            },
        };
        let flag = match name {
            "grid" => &mut self.show_grid,
            "ruler" => &mut self.relative_ruler,
            _ => {
                self.report_error(format!("unknown option: {argument}"));
                return;
            }
        };
        *flag = action.apply(*flag);
    }

    /// `:e file.svg` — SVG を読み込む (§4.4)。
    ///
    /// 読み込みは元のドキュメントを丸ごと置き換えるので、履歴も畳んで作り直す。
    /// 未保存の変更があるときは `:e!` でないと通さない (`:q` と同じ扱い)。
    fn edit_file(&mut self, argument: Option<&str>, force: bool) {
        let Some(path) = argument.filter(|a| !a.is_empty()).map(PathBuf::from) else {
            self.report_error("usage: :e <file.svg>");
            return;
        };
        if !force && self.is_modified() {
            self.report_error("unsaved changes: use :e! to discard");
            return;
        }
        match svg::read_file(&path) {
            Ok(document) => {
                let count = document.object_count();
                self.reset_document(document);
                self.document.file = Some(path.clone());
                self.report_info(format!("read {}: {count} object(s)", path.display()));
            }
            Err(error) => self.report_error(format!("read failed: {error}")),
        }
    }

    /// `:enew` — 白紙から始める (§4.4)。
    fn new_document(&mut self, force: bool) {
        if !force && self.is_modified() {
            self.report_error("unsaved changes: use :enew! to discard");
            return;
        }
        self.reset_document(Document::default());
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
        self.cursor = self.clamp_to_grid(Point::new(
            self.document.canvas.width / 2.0,
            self.document.canvas.height / 2.0,
        ));
    }

    /// `:fill #RRGGBB` / `:fill none` — 対象の塗り (§4.4)。
    fn set_fill(&mut self, argument: Option<&str>) {
        let Some(argument) = argument.map(str::trim).filter(|a| !a.is_empty()) else {
            self.report_error("usage: :fill #RRGGBB | :fill none");
            return;
        };
        let Some(fill) = parse_fill(argument) else {
            self.report_error(format!("bad color: {argument}"));
            return;
        };
        self.restyle(StylePatch {
            fill: Some(fill),
            ..StylePatch::default()
        });
    }

    /// `:stroke #RRGGBB [width]` — 対象の線 (§4.4)。
    fn set_stroke(&mut self, argument: Option<&str>) {
        let Some(argument) = argument.map(str::trim).filter(|a| !a.is_empty()) else {
            self.report_error("usage: :stroke #RRGGBB [width]");
            return;
        };
        let mut parts = argument.split_whitespace();
        let Some(color) = parts.next().and_then(parse_color) else {
            self.report_error(format!("bad color: {argument}"));
            return;
        };
        let width = match parts.next() {
            Some(text) => match text.parse::<f64>() {
                Ok(width) if width > 0.0 => Some(width),
                _ => {
                    self.report_error(format!("bad width: {text}"));
                    return;
                }
            },
            None => None,
        };
        self.restyle(StylePatch {
            stroke: Some(color),
            stroke_width: width,
            ..StylePatch::default()
        });
    }

    /// スタイルの変更を暗黙の対象 (§3.2) へ適用する。
    ///
    /// 対象ごとに、指定した属性だけを変える。対象が無ければエラー。ペンには
    /// 落ちない — 描いた直後はカーソルが図形の上にあるので、ペンのつもりで
    /// 描いたばかりの図形を塗り替えてしまう (§9)。ペンは `:set` で変える。
    fn restyle(&mut self, patch: StylePatch) {
        let Some(targets) = self.require(TargetPolicy::Implicit) else {
            return;
        };
        let before: Vec<Object> = targets
            .iter()
            .filter_map(|&z| self.document.object_at_z(z).cloned())
            .collect();
        let after: Vec<Object> = before
            .iter()
            .map(|object| Object {
                style: patch.apply(object.style),
                ..object.clone()
            })
            .collect();
        self.consume_selection();
        // 何も変わらないなら履歴に積まない。積むと未保存扱いになる (§9)。
        if before.iter().zip(&after).all(|(b, a)| b.style == a.style) {
            return;
        }
        self.history.push(
            EditCommand::new(CommandKind::Replace { before, after }),
            &mut self.document,
        );
    }

    /// `:resize WxH` — キャンバスサイズ (§4.4)。ドキュメントの編集なので履歴に積む。
    fn resize_canvas(&mut self, argument: Option<&str>) {
        let parsed = argument
            .and_then(|a| a.split_once(['x', 'X']))
            .and_then(
                |(width, height)| match (width.trim().parse(), height.trim().parse()) {
                    (Ok(width), Ok(height)) => Some(Size::new(width, height)),
                    _ => None,
                },
            );
        let Some(size) = parsed.filter(|s| s.width > 0.0 && s.height > 0.0) else {
            self.report_error("usage: :resize WxH");
            return;
        };
        self.history.push(
            EditCommand::new(CommandKind::Resize {
                from: self.document.canvas,
                to: size,
            }),
            &mut self.document,
        );
        self.cursor = self.clamp_to_grid(self.cursor);
    }

    /// `:move X Y` `:scale N[%]` `:rotate N` — 数値指定の変形 (§4.4)。
    ///
    /// 対話版と違って即座に確定する。基準点は対話版の大文字と同じく対象自身の中心。
    /// 引数を先に読む。読めなければ対象を掴まず、選択も残す。
    fn command_transform(&mut self, verb: TransformVerb, argument: Option<&str>) {
        let Some(argument) = argument.filter(|a| !a.is_empty()) else {
            self.report_error("missing amount");
            return;
        };
        let (mut delta, mut scale, mut angle) = (Vec2::ZERO, Vec2::new(1.0, 1.0), 0.0);
        let parsed = match verb {
            TransformVerb::Move => parse_pair(argument).map(|(x, y)| delta = Vec2::new(x, y)),
            TransformVerb::ScaleAtCenter | TransformVerb::Scale => {
                // 対話版と同じ下限 (1%) を守る。0 に近い倍率は図形を潰す (§9)。
                match argument.trim_end_matches('%').trim().parse::<f64>() {
                    Ok(percent) if percent / 100.0 >= MIN_SCALE => {
                        scale = Vec2::new(percent / 100.0, percent / 100.0);
                        Some(())
                    }
                    _ => None,
                }
            }
            TransformVerb::RotateAtCenter | TransformVerb::Rotate => {
                argument.trim().parse::<f64>().ok().map(|n| angle = n)
            }
        };
        if parsed.is_none() {
            self.report_error(format!("bad argument: {argument}"));
            return;
        }
        if !self.start_transform(verb) {
            return;
        }
        if let Some(pending) = self.transform_mut() {
            pending.delta = delta;
            pending.scale = scale;
            pending.angle = angle;
        }
        self.confirm_transform();
    }

    fn request_quit(&mut self, force: bool) {
        if !force && self.is_modified() {
            self.report_error("unsaved changes: use :wq to save, :q! to discard");
            return;
        }
        self.quit = true;
    }

    fn report_info(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            is_error: false,
        });
    }

    fn report_error(&mut self, text: impl Into<String>) {
        self.message = Some(Message {
            text: text.into(),
            is_error: true,
        });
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
    fn jump_history(&mut self, direction: JumpDirection, count: u32) {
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
            self.report_error(match direction {
                JumpDirection::Back => "at the oldest jump",
                JumpDirection::Forward => "at the newest jump",
            });
        }
    }

    // --- ビュー (§4.1 の `zz` `zi` `zo`) ---

    /// 表示領域の大きさと DPI を伝える。ウィンドウ側から毎フレーム呼ぶ。
    pub fn set_view_area(&mut self, area: Size, dpi: f64) {
        self.view.set_area(area, dpi, self.document.canvas);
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
    fn clamp_to_canvas(&self, p: Point) -> Point {
        let canvas = self.document.canvas;
        Point::new(p.x.clamp(0.0, canvas.width), p.y.clamp(0.0, canvas.height))
    }
}

/// 2つの外接矩形が `margin` 以内に近づいているか。輪郭までの距離を測る前の粗い判定。
///
/// 図形は自分の外接矩形の内側にあるので、矩形どうしが `margin` より離れていれば、
/// 中身どうしも必ず `margin` より離れている。逆は言えないので、ここを通ったものだけ
/// 正確に測り直す。
fn bounds_near(a: Rect, b: Rect, margin: f64) -> bool {
    a.x0 <= b.x1 + margin && b.x0 <= a.x1 + margin && a.y0 <= b.y1 + margin && b.y0 <= a.y1 + margin
}

/// 点を面積 0 の矩形として扱う。[`bounds_near`] に渡すため。
fn point_bounds(point: Point) -> Rect {
    Rect::new(point.x, point.y, point.x, point.y)
}

/// 真偽の設定をどう変えるか (§4.4)。`opt` / `noopt` / `opt!` に対応する。
#[derive(Debug, Clone, Copy)]
enum BoolOption {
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

/// 塗りの指定を読む。`none` は塗りなし (§4.4)。読めなければ `None`。
fn parse_fill(text: &str) -> Option<Option<Color>> {
    match text.trim() {
        "none" => Some(None),
        color => parse_color(color).map(Some),
    }
}

/// `#RRGGBB` を読む (§4.4)。
fn parse_color(text: &str) -> Option<Color> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{DEFAULT_CANVAS, RotatedRect};
    use crate::input::key::Key;
    use vello::kurbo::PathEl;
    use vello::kurbo::Size;

    pub(super) fn editor_at(x: f64, y: f64) -> Editor {
        Editor {
            cursor: Point::new(x, y),
            ..Editor::default()
        }
    }

    /// vim風記法の文字列を順に食わせる。
    pub(super) fn feed(editor: &mut Editor, keys: &str) {
        for key in Key::parse_seq(keys).unwrap() {
            editor.feed_key(key);
        }
    }

    /// 作図中の確定点。まだドキュメントには入っていない。
    fn points_of(editor: &Editor) -> Vec<Point> {
        editor.draw().unwrap().points.clone()
    }

    /// うっすら出ている候補を線分として読む。パス以外や潰れているときは None。
    fn preview_line(editor: &Editor) -> Option<Line> {
        match editor.drawing_preview() {
            Some(Shape::Path(path)) => match path.elements() {
                [PathEl::MoveTo(a), PathEl::LineTo(b)] => Some(Line::new(*a, *b)),
                _ => None,
            },
            _ => None,
        }
    }

    /// 作図中の確定済みを、パスの要素として読む。図形が混ざると先頭の1つだけを見る。
    fn path_of(editor: &Editor) -> Vec<PathEl> {
        match editor.drawing_shapes().first() {
            Some(Shape::Path(path)) => path.elements().to_vec(),
            _ => Vec::new(),
        }
    }

    /// (x, y) から右へ 2グリッドの線を1本描く。描き終わるとカーソルは終点に残る。
    ///
    /// 始点はグリッドの倍数に置く。代表点 (= 始点) も自動的に交点に乗る。
    fn draw_line_at(editor: &mut Editor, x: f64, y: f64) {
        assert_eq!(x % DEFAULT_GRID, 0.0, "始点はグリッド交点に置く");
        assert_eq!(y % DEFAULT_GRID, 0.0, "始点はグリッド交点に置く");
        editor.cursor = Point::new(x, y);
        feed(editor, "i2l<Space><Esc>");
    }

    /// `draw_line_at(x, y)` で描いた線の代表点。代表点はパスの始点 (§4.1)。
    fn anchor_of(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    /// ドキュメントにあるオブジェクトの代表点を z順に並べる。
    fn anchors(editor: &Editor) -> Vec<Point> {
        editor
            .document
            .objects_in_z_order()
            .map(|o| o.anchor())
            .collect()
    }

    // --- M1 から引き継いだカーソル移動 ---

    #[test]
    fn hjklはグリッド単位で動く() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::Right(1)));
        assert_eq!(editor.cursor(), Point::new(88.0, 80.0));
        editor.apply(Command::Move(Motion::Down(1)));
        assert_eq!(editor.cursor(), Point::new(88.0, 88.0));
        editor.apply(Command::Move(Motion::Left(1)));
        editor.apply(Command::Move(Motion::Up(1)));
        assert_eq!(editor.cursor(), Point::new(80.0, 80.0));
    }

    #[test]
    fn カウントはグリッドの倍数移動になる() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::Down(10)));
        assert_eq!(editor.cursor(), Point::new(80.0, 160.0));
    }

    #[test]
    fn カーソルはキャンバス内に留まる() {
        let mut editor = editor_at(8.0, 8.0);
        editor.apply(Command::Move(Motion::Up(100)));
        editor.apply(Command::Move(Motion::Left(100)));
        assert_eq!(editor.cursor(), Point::ZERO);

        editor.apply(Command::Move(Motion::Down(10_000)));
        editor.apply(Command::Move(Motion::Right(10_000)));
        assert_eq!(editor.cursor(), Point::new(800.0, 600.0));
    }

    #[test]
    fn 端に寄せてもグリッド交点から外れない() {
        let mut editor = Editor::default();
        editor.document.canvas = Size::new(805.0, 605.0);
        editor.apply(Command::Move(Motion::LineEnd));
        assert_eq!(editor.cursor().x, 800.0);
        editor.apply(Command::Move(Motion::ColumnEnd));
        assert_eq!(editor.cursor().y, 600.0);
    }

    #[test]
    fn 行の端は_y_を保つ() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::LineEnd));
        assert_eq!(editor.cursor(), Point::new(800.0, 80.0));
        editor.apply(Command::Move(Motion::LineStart));
        assert_eq!(editor.cursor(), Point::new(0.0, 80.0));
    }

    #[test]
    fn 列の端は_x_を保つ() {
        let mut editor = editor_at(80.0, 80.0);
        editor.apply(Command::Move(Motion::ColumnEnd));
        assert_eq!(editor.cursor(), Point::new(80.0, 600.0));
        editor.apply(Command::Move(Motion::ColumnStart));
        assert_eq!(editor.cursor(), Point::new(80.0, 0.0));
    }

    #[test]
    fn 端の組み合わせでキャンバスの角に届く() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "gg0");
        assert_eq!(editor.cursor(), Point::ZERO);
        feed(&mut editor, "G$");
        assert_eq!(editor.cursor(), Point::new(800.0, 600.0));
    }

    #[test]
    fn 初期カーソルはグリッド交点にある() {
        let editor = Editor::default();
        let c = editor.cursor();
        assert_eq!(c.x % DEFAULT_GRID, 0.0);
        assert_eq!(c.y % DEFAULT_GRID, 0.0);
    }

    // --- ドローモード (§4.2、頂点方式) ---

    /// 確定済みオブジェクトのパス要素を取り出す。
    fn object_path(editor: &Editor, index: usize) -> Vec<PathEl> {
        editor.document.layers()[0].objects[index]
            .shape
            .to_path()
            .elements()
            .to_vec()
    }

    #[test]
    fn グリッドを広げてもwの着地点で掴める() {
        // 許容半径を既定値で固定していた頃は、`:set gridwidth=32` のあと `w` で飛んだ先が
        // 対象から 16px 離れ、`x` が黙って空振りしていた。
        for width in [8.0_f64, 16.0, 32.0, 64.0] {
            let mut editor =
                editor_with_shapes(vec![Shape::rect(Rect::new(80.0, 80.0, 160.0, 160.0))]);
            editor.cursor = Point::new(8.0, 8.0);
            feed(&mut editor, &format!(":set gridwidth={width}<CR>w"));
            feed(&mut editor, "x");
            assert_eq!(
                editor.document.object_count(),
                0,
                "grid={width} で w の着地点から x が効かない"
            );
        }
    }

    // --- 図形挿入 (§4.2 の `R` `C`) ---

    /// レイヤーを差し替えて図形を並べる。z順は引数の順。
    fn editor_with_shapes(shapes: Vec<Shape>) -> Editor {
        let mut editor = Editor::default();
        let mut layer = crate::document::Layer::new("layer0");
        for shape in shapes {
            let object = editor.document.new_object(shape, Style::default());
            layer.objects.push(object);
        }
        editor.document.replace_layers(vec![layer]);
        editor
    }

    #[test]
    fn wで飛んだ図形の上でそのまま編集できる() {
        // 代表点が輪郭から離れていると、着地した先で `x` が空振りする。
        // 楕円の中心を代表点にしていた頃に実際に起きた (§9)。
        let shapes = vec![
            Shape::rect(Rect::new(400.0, 304.0, 464.0, 344.0)),
            Shape::Ellipse(Ellipse::new(
                Point::new(544.0, 344.0),
                Vec2::new(48.0, 32.0),
                0.0,
            )),
        ];
        for index in 0..shapes.len() {
            let mut editor = editor_with_shapes(shapes.clone());
            editor.cursor = Point::new(8.0, 8.0);
            feed(&mut editor, &"w".repeat(index + 1));
            feed(&mut editor, "x");
            assert_eq!(
                editor.document.object_count(),
                shapes.len() - 1,
                "{}番目の図形へ w で飛んだ先で x が効かない",
                index
            );
        }
    }

    #[test]
    fn 図形の代表点は輪郭の上にある() {
        for shape in [
            Shape::rect(Rect::new(400.0, 304.0, 464.0, 344.0)),
            Shape::Ellipse(Ellipse::new(
                Point::new(544.0, 344.0),
                Vec2::new(48.0, 32.0),
                0.0,
            )),
        ] {
            let editor = editor_with_shapes(vec![shape]);
            let object = editor.document.object_at_z(0).unwrap();
            assert!(
                object.distance_to(object.anchor()) <= editor.hit_radius(),
                "代表点 {:?} が輪郭から離れている",
                object.anchor()
            );
        }
    }

    #[test]
    fn rで矩形を描くと矩形のまま入る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "iR3l2j<Space><Esc>");
        assert_eq!(
            editor.document.layers()[0].objects[0].shape,
            Shape::rect(Rect::new(80.0, 80.0, 104.0, 96.0))
        );
    }

    #[test]
    fn eで描く楕円は対角の外接矩形に収まる() {
        // 矩形と同じ区間から出るので、`R` と `E` で操作が割れない (§4.2)。
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "iE2l1j<Space><Esc>");
        assert_eq!(
            editor.document.layers()[0].objects[0].shape,
            Shape::Ellipse(Ellipse::new(
                Point::new(88.0, 84.0),
                Vec2::new(8.0, 4.0),
                0.0
            ))
        );
    }

    #[test]
    fn 潰れた図形は作られない() {
        let mut editor = editor_at(80.0, 80.0);
        // 縦に動いていないので高さ 0。確定を受け付けない。
        feed(&mut editor, "iR3l<Space><Esc>");
        assert_eq!(editor.document.object_count(), 0);
    }

    #[test]
    fn 図形の候補はescでは確定しない() {
        // ESC が捨てるのは未確定の候補だけ。確定には Space が要る (§4.2)。
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "iR3l2j<Esc>");
        assert_eq!(editor.document.object_count(), 0);
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn spaceで確定した図形はescで残る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "iR3l2j<Space><Esc>");
        assert_eq!(
            editor.document.layers()[0].objects[0].shape,
            Shape::rect(Rect::new(80.0, 80.0, 104.0, 96.0))
        );
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn bsは直前に確定した図形を取り消す() {
        // 種類によらず「直前の Space を無かったことにする」で揃えている (§4.2)。
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "iR3l2j<Space>");
        assert_eq!(points_of(&editor).len(), 2, "確定点が増える");
        feed(&mut editor, "<BS>");
        assert_eq!(
            points_of(&editor),
            vec![Point::new(80.0, 80.0)],
            "始点だけに戻る"
        );
        feed(&mut editor, "<Esc>");
        assert_eq!(editor.document.object_count(), 0, "図形も消えている");
    }

    #[test]
    fn 種類は明示的に変えるまで続く() {
        // 矩形を続けて描くのに R を押し直さなくてよい (§4.2)。
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "iR2l2j<Space>2l2j<Space><Esc>");
        assert_eq!(editor.document.object_count(), 2);
        for object in &editor.document.layers()[0].objects {
            assert!(matches!(object.shape, Shape::Rect(_)), "2つとも矩形");
        }
    }

    #[test]
    fn pでパスへ戻せる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "iR2l2j<Space>P2l2j<Space><Esc>");
        let kinds: Vec<&str> = editor.document.layers()[0]
            .objects
            .iter()
            .map(|o| match o.shape {
                Shape::Path(_) => "path",
                Shape::Rect(_) => "rect",
                Shape::Ellipse(_) => "ellipse",
            })
            .collect();
        assert_eq!(kinds, vec!["rect", "path"]);
    }

    #[test]
    fn 矩形を挟むとパスはそこで途切れる() {
        // 図形の起点は「押した瞬間のカーソル」ではなく「直前に確定した点」(§4.2)。
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l<Space>R2l2j<Space><Esc>");
        assert_eq!(editor.document.object_count(), 2);
        assert_eq!(
            object_path(&editor, 0),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(104.0, 80.0)),
            ]
        );
        assert_eq!(
            editor.document.layers()[0].objects[1].shape,
            Shape::rect(Rect::new(104.0, 80.0, 120.0, 96.0))
        );
    }

    #[test]
    fn iでドローモードに入り始点が置かれる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i");
        assert_eq!(editor.mode(), Mode::Draw);
        assert_eq!(points_of(&editor), vec![Point::new(80.0, 80.0)]);
        // カーソルが始点に重なっている間は候補も出ない
        assert_eq!(preview_line(&editor), None);
    }

    #[test]
    fn 移動だけでは線を確定しない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l2j");
        assert_eq!(points_of(&editor), vec![Point::new(80.0, 80.0)]);
        // 始点からカーソルまで候補が出る
        assert_eq!(
            preview_line(&editor),
            Some(Line::new((80.0, 80.0), (104.0, 96.0)))
        );
    }

    #[test]
    fn spaceで頂点を打つと斜め線が引ける() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l3j<Space>");
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(104.0, 104.0)),
            ]
        );
        // 打った直後はラバーバンドが消える
        assert_eq!(preview_line(&editor), None);
    }

    #[test]
    fn 同じ位置に頂点を打っても長さ0の線を作らない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i<Space><Space>");
        assert_eq!(points_of(&editor), vec![Point::new(80.0, 80.0)]);
    }

    #[test]
    fn backspaceで頂点を取り消してもカーソルは動かない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l<Space>3j<Space><BS>");
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(104.0, 80.0)),
            ]
        );
        // カーソルは取り消した頂点の位置に残り、ラバーバンドが張り直される
        assert_eq!(editor.cursor(), Point::new(104.0, 104.0));
        assert_eq!(
            preview_line(&editor),
            Some(Line::new((104.0, 80.0), (104.0, 104.0)))
        );
    }

    #[test]
    fn backspaceで始点まで消しても打ち直せる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<BS><BS>");
        assert!(path_of(&editor).is_empty());
        assert_eq!(preview_line(&editor), None);
        // 次の Space が新しい始点になる
        feed(&mut editor, "<Space>l<Space>");
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(88.0, 80.0)),
                PathEl::LineTo(Point::new(96.0, 80.0)),
            ]
        );
    }

    #[test]
    fn escで確定してノーマルへ戻る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i5l<Space><Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(editor.draw().is_none());
        assert_eq!(editor.document.object_count(), 1);
        assert!(editor.is_modified());
    }

    #[test]
    fn 確定時に未確定のラバーバンド区間は捨てられる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l<Space>3l<Esc>");
        assert_eq!(
            object_path(&editor, 0),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(104.0, 80.0)),
            ]
        );
    }

    #[test]
    fn 頂点を打たずに抜けてもオブジェクトを作らない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i<Esc>");
        assert_eq!(editor.document.object_count(), 0);
        assert!(!editor.is_modified());

        // 移動だけして頂点を打たなかった場合も同じ
        feed(&mut editor, "ill<Esc>");
        assert_eq!(editor.document.object_count(), 0);
    }

    #[test]
    fn enterで確定して続きから新しいパスを始める() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l<Space><CR>3j<Space><Esc>");
        // 繋がったパスごとに別オブジェクトになる
        assert_eq!(editor.document.object_count(), 2);
        assert_eq!(
            object_path(&editor, 0),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(104.0, 80.0)),
            ]
        );
        assert_eq!(
            object_path(&editor, 1),
            vec![
                PathEl::MoveTo(Point::new(104.0, 80.0)),
                PathEl::LineTo(Point::new(104.0, 104.0)),
            ]
        );
    }

    #[test]
    fn 線を打つ前のenterは始点を置き直すだけ() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l<CR>");
        assert_eq!(editor.mode(), Mode::Draw);
        assert_eq!(editor.document.object_count(), 0);
        assert_eq!(points_of(&editor), vec![Point::new(104.0, 80.0)]);
    }

    #[test]
    fn 確定後はノーマルモードのモーションが効く() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space><Esc>gg");
        assert_eq!(editor.cursor(), Point::new(88.0, 0.0));
        assert_eq!(editor.document.object_count(), 1);
    }

    // --- オブジェクトを対象に取る操作 (§3.2, §4.1) ---

    #[test]
    fn カーソル直下のオブジェクトを判定する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        assert_eq!(editor.object_under_cursor(), Some(0));

        // 線から許容半径を超えて離れると外れる
        let radius = editor.hit_radius();
        editor.cursor = Point::new(96.0, 96.0 + radius * 2.0);
        assert_eq!(editor.object_under_cursor(), None);
        // 半径ぎりぎりなら拾う
        editor.cursor = Point::new(96.0, 96.0 + radius);
        assert_eq!(editor.object_under_cursor(), Some(0));
    }

    #[test]
    fn 重なった線はz順で上のものを拾う() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        assert_eq!(editor.object_under_cursor(), Some(1));
    }

    #[test]
    fn wで次のオブジェクトの代表点へ飛ぶ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        assert_eq!(
            anchors(&editor),
            vec![anchor_of(96.0, 96.0), anchor_of(296.0, 200.0)]
        );

        // どのオブジェクトにも乗っていない位置からは先頭へ
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), anchor_of(96.0, 96.0));
        // 乗っている状態からは次へ
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), anchor_of(296.0, 200.0));
        // 末尾では止まる
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), anchor_of(296.0, 200.0));
    }

    #[test]
    fn bで前のオブジェクトへ戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);

        // 描き終わったカーソルは2本目の線の上にある
        feed(&mut editor, "b");
        assert_eq!(
            editor.cursor(),
            anchor_of(96.0, 96.0),
            "乗っている線の1つ前へ"
        );
        feed(&mut editor, "b");
        assert_eq!(editor.cursor(), anchor_of(96.0, 96.0), "先頭で止まる");

        // どこにも乗っていない位置からは末尾へ
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "b");
        assert_eq!(editor.cursor(), anchor_of(296.0, 200.0));
    }

    #[test]
    fn wはカウントで飛ばせる() {
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0 + f64::from(i) * 200.0, 96.0);
        }
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "3w");
        assert_eq!(editor.cursor(), anchor_of(496.0, 96.0));
    }

    #[test]
    fn オブジェクトが無ければwは動かない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), Point::new(80.0, 80.0));
    }

    #[test]
    fn dwで次のオブジェクトを削除する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        editor.cursor = Point::new(0.0, 400.0);

        feed(&mut editor, "dw");
        assert_eq!(editor.document.object_count(), 1);
        assert_eq!(anchors(&editor), vec![anchor_of(296.0, 200.0)]);
    }

    #[test]
    fn カウント付きのdwで複数まとめて削除する() {
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0 + f64::from(i) * 200.0, 96.0);
        }
        editor.cursor = Point::new(0.0, 400.0);

        feed(&mut editor, "2dw");
        assert_eq!(editor.document.object_count(), 1);
        assert_eq!(anchors(&editor), vec![anchor_of(496.0, 96.0)]);
    }

    #[test]
    fn xでカーソル直下のオブジェクトを削除する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);

        // 2本目の終点にカーソルが残っている
        feed(&mut editor, "x");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)]);

        // 何も無いところで押しても何も起きない
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "x");
        assert_eq!(editor.document.object_count(), 1);
    }

    #[test]
    fn 位置モーションは通過ルールで対象を決める() {
        // 掠める線分の上にあるものだけが対象 (§4.1)。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        draw_line_at(&mut editor, 96.0, 304.0); // ずっと下

        // 上の線の始点から真下へ抜ける。下の線には届かない距離で止める。
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "d5j");
        assert_eq!(
            anchors(&editor),
            vec![anchor_of(96.0, 304.0)],
            "通った線分が掠めたものだけ消える"
        );
    }

    #[test]
    fn 通過ルールは掠めなければ対象にしない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        // 線から許容半径を超えて離れた場所を横切る
        let radius = editor.hit_radius();
        editor.cursor = Point::new(96.0, 96.0 + radius * 4.0);
        feed(&mut editor, "d5l");
        assert_eq!(
            editor.document.object_count(),
            1,
            "掠めていないので消えない"
        );
    }

    #[test]
    fn dwは経路上のオブジェクトをまとめて対象にする() {
        // 一直線に3本並べると、w のジャンプ線分が間のものも掠める。
        // vim の `dw` が単語間の空白ごと消すのと同じ近似 (§9)。
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0 + f64::from(i) * 40.0, 96.0);
        }
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "2dw");
        assert_eq!(
            editor.document.object_count(),
            0,
            "出発点から2つ先まで、経路が通ったものすべて"
        );
    }

    #[test]
    fn 離れて置かれていれば_dwは次の1つだけを消す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 304.0);

        // どちらにも乗っていない位置から、1本目だけを通る
        editor.cursor = Point::new(0.0, 96.0);
        feed(&mut editor, "dw");
        assert_eq!(anchors(&editor), vec![anchor_of(296.0, 304.0)]);
    }

    // --- ヤンクとペースト (§4.1, §9) ---

    #[test]
    fn ヤンクしてカーソル位置に相対配置で貼る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);

        // 線の終点 (116,100) でヤンク
        editor.cursor = Point::new(112.0, 96.0);
        feed(&mut editor, "yy");
        assert_eq!(editor.document.object_count(), 1, "ヤンクは複製しない");

        // 別の場所へ移って貼ると、ヤンク時のカーソルからの相対位置が保たれる
        editor.cursor = Point::new(216.0, 296.0);
        feed(&mut editor, "p");
        assert_eq!(editor.document.object_count(), 2);
        assert_eq!(
            anchors(&editor),
            // 握った位置 (112,96) が (216,296) に来るので、始点は 16 手前
            vec![anchor_of(96.0, 96.0), Point::new(200.0, 296.0)]
        );
    }

    #[test]
    fn 大文字pは代表点をカーソルに合わせて貼る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        // 始点ではなく終点でヤンクしても、P の持ち手は代表点 (始点)
        editor.cursor = Point::new(112.0, 96.0);
        feed(&mut editor, "yy");

        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "P");
        assert_eq!(
            anchors(&editor),
            vec![anchor_of(96.0, 96.0), Point::new(400.0, 400.0)],
            "貼り先の始点がカーソルに来る"
        );
    }

    #[test]
    fn 始点でヤンクすると大文字小文字のpは一致する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        // w で飛ぶとカーソルは代表点 (始点) に載る
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "wyy");
        assert_eq!(editor.cursor(), anchor_of(96.0, 96.0));

        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "p");
        let by_p = anchors(&editor);
        feed(&mut editor, "u");
        feed(&mut editor, "P");
        assert_eq!(anchors(&editor), by_p);
    }

    #[test]
    fn 貼ったオブジェクトには新しいidが振られる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(112.0, 96.0);
        feed(&mut editor, "yyp");
        let ids: Vec<_> = editor.document.objects_in_z_order().map(|o| o.id).collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
    }

    #[test]
    fn 空のレジスタで貼るとエラーになる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "p");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.document.object_count(), 0);
    }

    #[test]
    fn 削除した内容も貼り直せる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(112.0, 96.0);
        // ヤンクしてから削除
        feed(&mut editor, "yyx");
        assert_eq!(editor.document.object_count(), 0);

        editor.cursor = Point::new(200.0, 200.0);
        feed(&mut editor, "P");
        assert_eq!(anchors(&editor), vec![Point::new(200.0, 200.0)]);
    }

    #[test]
    fn 凹形状でも代表点は図形の上にある() {
        // コの字 (右へ→下へ→左へ)。バウンディングボックス中心は空白部分に落ちるが、
        // 始点なら図形の上にあるので、飛んだ先でそのまま操作できる。
        let mut editor = editor_at(200.0, 200.0);
        feed(&mut editor, "i8l<Space>8j<Space>8h<Space><Esc>");

        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), Point::new(200.0, 200.0));
        assert_eq!(
            editor.object_under_cursor(),
            Some(0),
            "飛び先が図形の上にある"
        );

        feed(&mut editor, "dd");
        assert_eq!(editor.document.object_count(), 0, "飛んだ先で削除できる");
    }

    // --- undo / redo (§3.1) ---

    #[test]
    fn uで直前の描画を取り消しctrlrでやり直す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        assert_eq!(editor.document.object_count(), 2);

        feed(&mut editor, "u");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)]);
        feed(&mut editor, "u");
        assert_eq!(editor.document.object_count(), 0);

        feed(&mut editor, "<C-r><C-r>");
        assert_eq!(editor.document.object_count(), 2);
    }

    #[test]
    fn 削除もundoで戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        feed(&mut editor, "x");
        assert_eq!(editor.document.object_count(), 1);

        feed(&mut editor, "u");
        assert_eq!(
            anchors(&editor),
            vec![anchor_of(96.0, 96.0), anchor_of(296.0, 200.0)],
            "並び順ごと戻る"
        );
    }

    #[test]
    fn ペーストもundoで戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(112.0, 96.0);
        feed(&mut editor, "yyp");
        assert_eq!(editor.document.object_count(), 2);
        feed(&mut editor, "u");
        assert_eq!(editor.document.object_count(), 1);
    }

    #[test]
    fn これ以上戻れないときは知らせる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "u");
        assert!(editor.message().is_some_and(|m| !m.is_error));
        feed(&mut editor, "<C-r>");
        assert!(editor.message().is_some());
    }

    #[test]
    fn undoで戻した状態から保存できる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        feed(&mut editor, "u");
        let svg = crate::svg::to_svg(&editor.document);
        assert!(!svg.contains("<path"), "取り消した線は書き出されない");
    }

    // --- ビジュアルモード (§4.3) ---

    #[test]
    fn vで通過したオブジェクトが選択に積まれる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v");
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection().len(), 1, "押した時点で直下が入る");

        // 下へ抜けると2本目も通過する
        feed(&mut editor, "8j");
        assert_eq!(editor.selection().len(), 2);
    }

    #[test]
    fn vの選択は戻っても解除されない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v8j8k");
        assert_eq!(editor.selection().len(), 2, "積み上げ式なので減らない");
    }

    #[test]
    fn ctrl_vは矩形に完全に含まれるものだけ選ぶ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        draw_line_at(&mut editor, 96.0, 160.0); // (96,160)-(112,160)

        // 1本目だけを完全に囲む矩形
        editor.cursor = Point::new(88.0, 88.0);
        feed(&mut editor, "<C-v>");
        feed(&mut editor, "4l2j");
        assert_eq!(editor.selection().len(), 1);

        // 矩形を広げると2本目も入る
        feed(&mut editor, "10j");
        assert_eq!(editor.selection().len(), 2);
    }

    #[test]
    fn ctrl_vは一部だけかかったものを選ばない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 幅16の線
        // 線の左半分しか覆わない矩形
        editor.cursor = Point::new(88.0, 88.0);
        feed(&mut editor, "<C-v>");
        feed(&mut editor, "2l2j");
        assert_eq!(editor.selection().len(), 0, "はみ出していれば選ばない");
    }

    #[test]
    fn ビジュアルモードのオペレータは即実行される() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v8jd");
        assert_eq!(editor.mode(), Mode::Normal, "実行後はノーマルへ戻る");
        assert_eq!(editor.document.object_count(), 0);
        assert!(editor.selection().is_empty());
    }

    #[test]
    fn オペレータの実行で選択が消費される() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v8j");
        assert_eq!(editor.selection().len(), 2);

        // 変形を確定したあとも選択は残らない (復元は `gv`)
        feed(&mut editor, "m4l<CR>");
        assert!(editor.selection().is_empty());
        assert_eq!(anchors(&editor).len(), 2, "対象は2本とも動いている");
        assert_eq!(anchors(&editor)[0], Point::new(128.0, 96.0));
    }

    #[test]
    fn escでビジュアルを抜けると選択が消える() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(editor.selection().is_empty());
    }

    // --- 変形 (§4.1) ---

    #[test]
    fn mで掴んで動かしenterで確定する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "m"); // 暗黙の対象 (カーソル直下) を掴む
        feed(&mut editor, "5l2j");
        // 掴んでいる間はカーソルも一緒に動く
        assert_eq!(editor.cursor(), Point::new(136.0, 112.0));
        feed(&mut editor, "<CR>");
        assert_eq!(anchors(&editor), vec![Point::new(136.0, 112.0)]);
    }

    #[test]
    fn 変形動詞は目的語を待たずに始まる() {
        // s の直後にそのまま量を指定できる。オペレータだった頃は `+` が
        // 目的語として解釈されて破棄されていた (§9)。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 幅16
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "s10+");
        assert!(
            editor.transform_label().is_some(),
            "押した時点で変形が始まる"
        );
        feed(&mut editor, "<CR>");

        let bounds = editor.document.object_at_z(0).unwrap().bounding_box();
        assert!((bounds.x1 - bounds.x0 - 17.6).abs() < 1e-6, "+10%");
    }

    #[test]
    fn 回転も直接量を指定できる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "r90l<CR>");

        let bounds = editor.document.object_at_z(0).unwrap().bounding_box();
        assert!((bounds.y1 - 112.0).abs() < 1e-6, "始点を支点に真下へ倒れる");
    }

    #[test]
    fn 対象がなければ変形はエラーになる() {
        let mut editor = editor_at(400.0, 400.0);
        feed(&mut editor, "s");
        assert!(editor.transform_label().is_none());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn ビジュアルで選んでから変形できる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v8j");
        assert_eq!(editor.selection().len(), 2);

        feed(&mut editor, "m4l<CR>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert_eq!(anchors(&editor)[0], Point::new(128.0, 96.0));
        assert_eq!(anchors(&editor)[1], Point::new(128.0, 160.0));
    }

    #[test]
    fn vの軌跡が記録され抜けると消える() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v");
        assert_eq!(editor.visual_trail(), [Point::new(96.0, 96.0)]);
        feed(&mut editor, "4l2j");
        assert_eq!(
            editor.visual_trail(),
            [
                Point::new(96.0, 96.0),
                Point::new(128.0, 96.0),
                Point::new(128.0, 112.0)
            ]
        );

        feed(&mut editor, "<Esc>");
        assert!(editor.visual_trail().is_empty());
    }

    #[test]
    fn 矩形選択では軌跡を描かない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "<C-v>4l2j");
        assert!(
            editor.visual_trail().is_empty(),
            "矩形そのものが見えるので不要"
        );
        assert!(editor.visual_rect().is_some());
    }

    #[test]
    fn 変形はescで確定する() {
        // 量を調整したあとはほぼ必ず残したいので、確定に余分な打鍵を要求しない。
        // ドローモードの ESC が「確定してノーマルへ」であるのとも揃う (§9)。
        for confirm in ["<Esc>", "<CR>"] {
            let mut editor = Editor::default();
            draw_line_at(&mut editor, 96.0, 96.0);
            editor.cursor = Point::new(96.0, 96.0);

            feed(&mut editor, &format!("m5l2j{confirm}"));
            assert_eq!(
                anchors(&editor),
                vec![anchor_of(136.0, 112.0)],
                "{confirm} で確定するはず"
            );
            assert_eq!(editor.cursor(), Point::new(136.0, 112.0), "カーソルも動く");
        }
    }

    #[test]
    fn 確定した変形はuで戻せる() {
        // ESC が確定になったぶん、取り消しは undo が引き受ける。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "m5l2j<Esc>u");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)], "形は元通り");
    }

    #[test]
    fn 変形中は他の編集を受け付けない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "s50+");

        // undo は履歴とプレビューを食い違わせるので通さない
        feed(&mut editor, "u");
        assert_eq!(editor.document.object_count(), 2);
        assert!(editor.message().is_some_and(|m| m.is_error));

        // 削除も通さない
        feed(&mut editor, "x");
        assert_eq!(editor.document.object_count(), 2);

        // 別の変形動詞で上書きされない
        feed(&mut editor, "r");
        assert_eq!(
            editor.transform_label().as_deref(),
            Some("SCALE 150%, 150%")
        );

        // 量の指定と確定は通る
        feed(&mut editor, "50+<CR>");
        assert!(editor.transform_label().is_none());
        let bounds = editor.document.object_at_z(0).unwrap().bounding_box();
        assert!(
            (bounds.x1 - bounds.x0 - 32.0).abs() < 1e-6,
            "+100% で幅が倍"
        );
    }

    #[test]
    fn 変形中に削除してもオブジェクトが失われない() {
        // 以前は x でプレビュー中のオブジェクトが消え、ESC でも戻らなかった。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "s50+x<Esc>");
        assert_eq!(editor.document.object_count(), 1);
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)], "形も元通り");
    }

    #[test]
    fn 変形はundoで戻せる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "m5l<CR>");
        assert_eq!(anchors(&editor), vec![Point::new(136.0, 96.0)]);

        feed(&mut editor, "u");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)]);
    }

    #[test]
    fn 小文字rはカーソルを支点に回す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        // 始点にカーソルを置いて 90度回すと、線は下向きになる
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "r90l<CR>");

        let bounds = editor.document.object_at_z(0).unwrap().bounding_box();
        assert!((bounds.x1 - 96.0).abs() < 1e-6, "支点の x に畳まれる");
        assert!((bounds.y1 - 112.0).abs() < 1e-6, "下へ伸びる");
    }

    #[test]
    fn 大文字rは対象の中心を支点に回す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 中心は (104,96)
        // カーソルを遠くに置いても、支点は対象の中心
        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "w"); // 選択のためカーソルを載せる
        feed(&mut editor, "R180l<CR>");

        // 180度回しても中心対称なので、位置は変わらない
        let bounds = editor.document.object_at_z(0).unwrap().bounding_box();
        assert!((bounds.x0 - 96.0).abs() < 1e-6);
        assert!((bounds.x1 - 112.0).abs() < 1e-6);
    }

    #[test]
    fn プラスとマイナスで縦横まとめて拡大縮小する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 幅16
        editor.cursor = Point::new(96.0, 96.0);
        // 支点が始点なので、100% 増やすと幅が倍になる
        feed(&mut editor, "s100+<CR>");

        let bounds = editor.document.object_at_z(0).unwrap().bounding_box();
        assert!((bounds.x1 - bounds.x0 - 32.0).abs() < 1e-6, "幅が倍");
    }

    /// パスの頂点がすべて有限か。
    fn all_finite(object: &Object) -> bool {
        let b = object.bounding_box();
        [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite())
    }

    #[test]
    fn 倍率は0を跨がない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "S100h");
        assert_eq!(editor.transform_label().as_deref(), Some("SCALE 1%, 100%"));
        feed(&mut editor, "300-");
        assert_eq!(editor.transform_label().as_deref(), Some("SCALE 1%, 1%"));
        feed(&mut editor, "<Esc>");
        assert!(all_finite(editor.document.object_at_z(0).unwrap()));
    }

    #[test]
    fn 潰すほど縮めてもundoで元に戻りnanにならない() {
        // 逆行列で戻していた頃は、倍率 0 の変形を undo すると座標が NaN になった。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        let before = editor.document.object_at_z(0).unwrap().clone();

        feed(&mut editor, "S100h<Esc>u");
        let after = editor.document.object_at_z(0).unwrap();
        assert!(all_finite(after));
        assert_eq!(after.shape, before.shape, "形はビット単位で元通り");
    }

    #[test]
    fn 降格した矩形もundoで矩形に戻る() {
        // 回転した矩形を軸ごとに拡大するとせん断が入り、パスへ降格する。
        // 逆行列で戻していた頃は、undo してもパスのままだった。
        let rect = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.5);
        let mut editor = editor_with_shapes(vec![Shape::Rect(rect)]);
        editor.cursor = editor.document.object_at_z(0).unwrap().anchor();

        feed(&mut editor, "S50l<Esc>");
        assert!(
            matches!(
                editor.document.object_at_z(0).unwrap().shape,
                Shape::Path(_)
            ),
            "前提: 非一様な拡大で降格する"
        );
        feed(&mut editor, "u");
        assert_eq!(
            editor.document.object_at_z(0).unwrap().shape,
            Shape::Rect(rect)
        );
    }

    #[test]
    fn 変形のプレビューはドキュメントを書き換えない() {
        let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "m5l");
        // ドキュメントは変形前のまま
        assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)]);
        // 描画にはプレビューの姿が出る
        let shown: Vec<Point> = editor.visible_objects().map(Object::anchor).collect();
        assert_eq!(shown, vec![Point::new(136.0, 96.0)]);
        assert!(!editor.is_modified(), "確定するまで未保存にならない");

        feed(&mut editor, "<Esc>");
        assert_eq!(anchors(&editor), vec![Point::new(136.0, 96.0)]);
        let shown: Vec<Point> = editor.visible_objects().map(Object::anchor).collect();
        assert_eq!(shown, anchors(&editor), "確定後はドキュメントと一致する");
        assert!(editor.is_modified());
    }

    #[test]
    fn 量を指定せずに確定しても未保存にならない() {
        // 以前はプレビューがドキュメントを書き換えて変更の旗を立てていたので、
        // `m<Esc>` だけで `:q` が拒否された。
        for keys in ["m<Esc>", "s<Esc>", "m5l5h<Esc>", "r10l10h<Esc>"] {
            let mut editor =
                editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
            editor.cursor = Point::new(96.0, 96.0);
            feed(&mut editor, keys);
            assert!(!editor.is_modified(), "{keys} で未保存になった");
            feed(&mut editor, ":q<CR>");
            assert!(editor.should_quit(), "{keys} のあと :q が拒否された");
        }
    }

    #[test]
    fn undoで保存した時点へ戻れば未保存ではなくなる() {
        let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "m5l<Esc>");
        assert!(editor.is_modified());
        feed(&mut editor, "u");
        assert!(!editor.is_modified());
    }

    #[test]
    fn 変形中のエラーは確定の仕方を案内する() {
        // ESC で確定、取り消しは u (M7)。古い案内 (Enter で確定、ESC で取消) を出さない。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "s50+x");
        let message = editor.message().expect("エラーが出る");
        assert!(message.is_error);
        assert!(message.text.contains("ESC to confirm"), "{}", message.text);
        assert!(!message.text.contains("cancel"), "{}", message.text);
    }

    // --- ドットリピート (§4.1) ---

    #[test]
    fn ドットで削除を別のオブジェクトに繰り返す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 304.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "dd");
        assert_eq!(editor.document.object_count(), 1);

        // 別のオブジェクトへ移って `.` を押すと、そちらが対象になる
        editor.cursor = Point::new(96.0, 304.0);
        feed(&mut editor, ".");
        assert_eq!(editor.document.object_count(), 0);
    }

    #[test]
    fn ドットで変形を繰り返す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 幅16
        draw_line_at(&mut editor, 96.0, 304.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "s100+<CR>");
        let first = editor.document.object_at_z(0).unwrap().bounding_box();
        assert!((first.x1 - first.x0 - 32.0).abs() < 1e-6);

        editor.cursor = Point::new(96.0, 304.0);
        feed(&mut editor, ".");
        let second = editor.document.object_at_z(1).unwrap().bounding_box();
        assert!(
            (second.x1 - second.x0 - 32.0).abs() < 1e-6,
            "同じ倍率が効く"
        );
    }

    #[test]
    fn ドットでペーストを繰り返す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "yy");

        editor.cursor = Point::new(200.0, 200.0);
        feed(&mut editor, "P");
        editor.cursor = Point::new(300.0, 300.0);
        feed(&mut editor, ".");
        assert_eq!(editor.document.object_count(), 3);
        assert_eq!(anchors(&editor)[2], Point::new(300.0, 300.0));
    }

    #[test]
    fn ドットはヤンクを繰り返さない() {
        // ヤンクはドキュメントを変えないので編集ではない (vim と同じ)。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 304.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "dd");
        assert_eq!(editor.document.object_count(), 1);

        // 2本目をヤンクしても、直前の編集は `dd` のまま
        editor.cursor = Point::new(96.0, 304.0);
        feed(&mut editor, "yy");
        feed(&mut editor, ".");
        assert_eq!(editor.document.object_count(), 0, "dd が繰り返された");
    }

    #[test]
    fn 繰り返す編集がなければエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, ".");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn ドットの再生では直前の編集が入れ替わらない() {
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0, 96.0 + f64::from(i) * 200.0);
        }
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "dd");

        // 何度押しても `dd` が繰り返される
        editor.cursor = Point::new(96.0, 296.0);
        feed(&mut editor, ".");
        editor.cursor = Point::new(96.0, 496.0);
        feed(&mut editor, ".");
        assert_eq!(editor.document.object_count(), 0);
    }

    // --- ヒントジャンプ (§4.1) ---

    #[test]
    fn fでオブジェクトへ飛ぶ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 304.0);
        editor.cursor = Point::new(0.0, 0.0);

        feed(&mut editor, "f");
        assert_eq!(editor.hints().unwrap().hints.len(), 2);
        // 2個なので1文字ラベル。2つ目を選ぶ。
        let second = editor.hints().unwrap().hints[1].label.clone();
        feed(&mut editor, &second);
        assert!(editor.hints().is_none());
        assert_eq!(editor.cursor(), anchor_of(296.0, 304.0));
    }

    #[test]
    fn オブジェクトがなければfはエラー() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "f");
        assert!(editor.hints().is_none());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn escでヒントを取り消す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(0.0, 0.0);

        feed(&mut editor, "f");
        assert!(editor.hints().is_some());
        feed(&mut editor, "<Esc>");
        assert!(editor.hints().is_none());
        assert_eq!(editor.cursor(), Point::new(0.0, 0.0), "カーソルは動かない");
    }

    #[test]
    fn ビジュアルモードのfは選択に追加する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 304.0);
        editor.cursor = Point::new(0.0, 0.0);

        feed(&mut editor, "v");
        assert_eq!(editor.selection().len(), 0);
        feed(&mut editor, "f");
        let second = editor.hints().unwrap().hints[1].label.clone();
        feed(&mut editor, &second);

        assert_eq!(editor.selection().len(), 1, "飛ばずに選択へ入る");
        assert_eq!(editor.cursor(), Point::new(0.0, 0.0), "カーソルは動かない");
        assert_eq!(editor.mode(), Mode::Visual);
    }

    #[test]
    fn ヒント中の他の打鍵は取り消しになる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        feed(&mut editor, "f");
        // ラベルにならない打鍵
        feed(&mut editor, "1");
        assert!(editor.hints().is_none());
    }

    #[test]
    fn ドローモードにfはない() {
        // 交点は規則的なので、相対目盛りを見て数えれば足りる (§9)。
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "i");
        feed(&mut editor, "f");
        assert!(editor.hints().is_none());
        assert_eq!(editor.mode(), Mode::Draw, "ドローモードのまま");
    }

    // --- モードと暗黙の対象 (§3.2, §4) ---

    #[test]
    fn ビジュアルからコロンで選択を保ってコマンドラインへ入る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v8j:");
        assert_eq!(editor.mode(), Mode::Command);
        assert_eq!(editor.selection().len(), 2, "入力中も選択は生きている");

        feed(&mut editor, "fill #ff0000<CR>");
        let red = Some(Color::from_rgb8(255, 0, 0));
        assert!(
            editor
                .document
                .objects_in_z_order()
                .all(|o| o.style.fill == red)
        );
        // 実行すると選択は消費されてノーマルへ戻る。gv で戻せる。
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(editor.selection().is_empty());
        feed(&mut editor, "gv");
        assert_eq!(editor.selection().len(), 2);
    }

    #[test]
    fn ビジュアルから数値指定変形を選択集合へ当てる() {
        // 以前は `:` でビジュアルを抜けると選択が消え、選択集合への分岐に届かなかった。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v8j:move 32 0<CR>");
        assert_eq!(
            anchors(&editor),
            vec![Point::new(128.0, 96.0), Point::new(128.0, 160.0)]
        );
        feed(&mut editor, "u");
        assert_eq!(
            anchors(&editor),
            vec![Point::new(96.0, 96.0), Point::new(96.0, 160.0)],
            "まとめて1つの undo 単位"
        );
    }

    #[test]
    fn コマンドラインをescで抜けると選択を保ってビジュアルへ戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v:fi<Esc>");
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection().len(), 1);

        // 空で Backspace を押して抜けても同じ
        feed(&mut editor, ":<BS>");
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection().len(), 1);

        // ノーマルから入ったならノーマルへ戻る
        feed(&mut editor, "<Esc>:<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn コマンドが失敗したら選択を保ってビジュアルへ戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v:fill red<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Visual, "打ち直せるように戻る");
        assert_eq!(editor.selection().len(), 1);
    }

    #[test]
    fn 空の選択はカーソル直下に落ちない() {
        // 以前は何も囲まない `<C-v>` で `d` を押すと、カーソル直下が消えた。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "<C-v>d");
        assert_eq!(editor.document.object_count(), 1, "消えない");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Visual, "エラーなら何も変えない");

        for keys in ["m", "y", ":fill #ff0000<CR>", ":rotate 10<CR>"] {
            feed(&mut editor, &format!("<Esc><C-v>{keys}"));
            assert!(editor.message().is_some_and(|m| m.is_error), "{keys}");
            assert_eq!(editor.mode(), Mode::Visual, "{keys}");
            assert_eq!(
                editor.document.object_at_z(0).unwrap().style,
                Style::default()
            );
        }
    }

    #[test]
    fn 対象が無ければどの操作もエラーになる() {
        // 以前は m はエラー、x と dd は無反応、:fill はペンへ切り替わり、と割れていた。
        for keys in [
            "x",
            "dd",
            "yy",
            "dw",
            "m",
            "s",
            "R",
            ":fill #ff0000<CR>",
            ":stroke #ff0000<CR>",
            ":move 8 8<CR>",
        ] {
            let mut editor = editor_at(400.0, 400.0);
            feed(&mut editor, keys);
            assert!(
                editor.message().is_some_and(|m| m.is_error),
                "{keys} がエラーにならない"
            );
            assert_eq!(editor.mode(), Mode::Normal, "{keys}");
        }
    }

    #[test]
    fn 変形中は変形モードにいる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v");
        feed(&mut editor, "r");
        assert_eq!(editor.mode(), Mode::Transform);
        assert!(
            editor.selection().is_empty(),
            "掴んだ時点で選択は消費される"
        );
        feed(&mut editor, "<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        feed(&mut editor, "gv");
        assert_eq!(editor.selection().len(), 1);
    }

    #[test]
    fn ヒント中も下のビジュアルは保たれる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 304.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "vf");
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection().len(), 1);
        feed(&mut editor, "<Esc>");
        assert_eq!(editor.mode(), Mode::Visual, "ESC はヒントだけを取り消す");
        assert_eq!(editor.selection().len(), 1);
    }

    // --- 選択の復元 (§4.3 の `gv`) ---

    #[test]
    fn gvで直前の選択を戻す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v8j");
        assert_eq!(editor.selection().len(), 2);

        // ESC で捨てた選択も戻せる
        feed(&mut editor, "<Esc>");
        assert!(editor.selection().is_empty());
        feed(&mut editor, "gv");
        assert_eq!(editor.selection().len(), 2);
        assert_eq!(editor.mode(), Mode::Visual);
    }

    #[test]
    fn オペレータで消費した選択もgvで戻せる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v8j");
        feed(&mut editor, "m4l<CR>");
        assert!(editor.selection().is_empty());

        feed(&mut editor, "gv");
        assert_eq!(editor.selection().len(), 2, "同じ2つが選び直される");
    }

    #[test]
    fn 消えたオブジェクトはgvで戻らない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v8jd");
        assert_eq!(editor.document.object_count(), 0);
        feed(&mut editor, "gv");
        assert!(editor.selection().is_empty());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn 選択したことがなければgvはエラー() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "gv");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Normal);
    }

    // --- スタイル指定 (§4.4) ---

    #[test]
    fn ペンはsetで変え以後に描くものへ効く() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, ":set stroke=#ff0000<CR>:set strokewidth=4<CR>");
        feed(&mut editor, ":set fill=#00ff00<CR>");
        assert_eq!(editor.default_style.stroke, Color::from_rgb8(255, 0, 0));
        assert_eq!(editor.default_style.stroke_width, 4.0);
        assert_eq!(editor.default_style.fill, Some(Color::from_rgb8(0, 255, 0)));
        assert!(!editor.is_modified(), "ペンはドキュメントの編集ではない");

        // 以後に描くものへ効く
        feed(&mut editor, "il<Space><Esc>");
        let style = editor.document.object_at_z(0).unwrap().style;
        assert_eq!(style.stroke, Color::from_rgb8(255, 0, 0));
        assert_eq!(style.stroke_width, 4.0);
        assert_eq!(style.fill, Some(Color::from_rgb8(0, 255, 0)));

        feed(&mut editor, ":set fill=none<CR>");
        assert_eq!(editor.default_style.fill, None);
    }

    #[test]
    fn ペンを変えても描いたばかりの図形は変わらない() {
        // 描いた直後はカーソルが図形の上にある。`:fill` がペンを兼ねていた頃は、
        // 次の色のつもりで描いたばかりの図形を塗り替えていた (§9)。
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "i2l<Space><Esc>");
        feed(&mut editor, ":set stroke=#ff0000<CR>");
        assert_eq!(
            editor.document.object_at_z(0).unwrap().style,
            Style::default()
        );
    }

    #[test]
    fn 対象がなければfillとstrokeはエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        for command in [":stroke #ff0000 4<CR>", ":fill #00ff00<CR>"] {
            feed(&mut editor, command);
            assert!(editor.message().is_some_and(|m| m.is_error), "{command}");
        }
        assert_eq!(editor.default_style, Style::default(), "ペンには落ちない");
    }

    #[test]
    fn ペンの不正な値はエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        for bad in [
            ":set fill=red<CR>",
            ":set stroke=none<CR>",
            ":set strokewidth=0<CR>",
            ":set strokewidth=abc<CR>",
        ] {
            feed(&mut editor, bad);
            assert!(editor.message().is_some_and(|m| m.is_error), "{bad}");
        }
        assert_eq!(editor.default_style, Style::default());
    }

    #[test]
    fn 選択したオブジェクトのスタイルを変える() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, ":fill #00ff00<CR>");
        let style = editor.document.object_at_z(0).unwrap().style;
        assert_eq!(style.fill, Some(Color::from_rgb8(0, 255, 0)));
        // 既定は変わらない
        assert_eq!(editor.default_style.fill, None);
    }

    #[test]
    fn スタイル変更はundoで戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        let before = editor.document.object_at_z(0).unwrap().style;

        feed(&mut editor, ":stroke #123456<CR>");
        assert_ne!(editor.document.object_at_z(0).unwrap().style, before);
        feed(&mut editor, "u");
        assert_eq!(editor.document.object_at_z(0).unwrap().style, before);
    }

    #[test]
    fn 複数の対象には指定した属性だけを当てる() {
        // 以前は先頭の対象のスタイルに変更を当てた1つの値を全員に配っていたので、
        // 線の色だけ変えたつもりで線幅も塗りも揃ってしまった。
        let mut editor = editor_with_shapes(vec![
            Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0)),
            Shape::rect(Rect::new(296.0, 96.0, 360.0, 160.0)),
        ]);
        let thick_filled = Object {
            style: Style {
                stroke_width: 6.0,
                fill: Some(Color::from_rgb8(0, 0, 255)),
                ..Style::default()
            },
            ..editor.document.object_at_z(1).unwrap().clone()
        };
        editor.document.replace_object(&thick_filled);

        // 2つを矩形で囲み、選択を持ったままコマンドラインへ入る。
        editor.cursor = Point::new(88.0, 88.0);
        feed(&mut editor, "<C-v>35l10j");
        assert_eq!(editor.selection().len(), 2);
        feed(&mut editor, ":stroke #ff0000<CR>");
        let styles: Vec<Style> = editor
            .document
            .objects_in_z_order()
            .map(|o| o.style)
            .collect();
        let red = Color::from_rgb8(255, 0, 0);
        assert_eq!(styles[0].stroke, red);
        assert_eq!(styles[1].stroke, red);
        assert_eq!(styles[0].stroke_width, 2.0, "線幅は各自のまま");
        assert_eq!(styles[1].stroke_width, 6.0, "線幅は各自のまま");
        assert_eq!(styles[0].fill, None, "塗りは各自のまま");
        assert_eq!(
            styles[1].fill,
            Some(Color::from_rgb8(0, 0, 255)),
            "塗りは各自のまま"
        );

        // 塗りだけを変えれば、線は各自のまま
        feed(&mut editor, "gv:fill #00ff00<CR>");
        let styles: Vec<Style> = editor
            .document
            .objects_in_z_order()
            .map(|o| o.style)
            .collect();
        assert_eq!(styles[1].stroke_width, 6.0);
        assert!(
            styles
                .iter()
                .all(|s| s.fill == Some(Color::from_rgb8(0, 255, 0)))
        );

        // undo で各自の元の値へ戻る
        feed(&mut editor, "uu");
        let styles: Vec<Style> = editor
            .document
            .objects_in_z_order()
            .map(|o| o.style)
            .collect();
        assert_eq!(styles[0], Style::default());
        assert_eq!(styles[1], thick_filled.style);
    }

    #[test]
    fn 塗りなしを指定できる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, ":fill #00ff00<CR>");
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, ":fill none<CR>");
        assert_eq!(editor.document.object_at_z(0).unwrap().style.fill, None);
    }

    #[test]
    fn 不正な色はエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        for bad in [":fill #xyz<CR>", ":stroke red<CR>", ":stroke #12345<CR>"] {
            feed(&mut editor, bad);
            assert!(editor.message().is_some_and(|m| m.is_error), "{bad}");
        }
    }

    #[test]
    fn 色の指定を読める() {
        assert_eq!(parse_color("#000000"), Some(Color::BLACK));
        assert_eq!(
            parse_color("#12abFF"),
            Some(Color::from_rgb8(0x12, 0xab, 0xff))
        );
        assert_eq!(parse_color("123456"), None, "# が要る");
        assert_eq!(parse_color("#1234567"), None, "桁が多い");
    }

    // --- 相対目盛り (§6) ---

    #[test]
    fn setで相対目盛りを切り替える() {
        let mut editor = Editor::default();
        assert!(!editor.relative_ruler, "既定では出さない");

        feed(&mut editor, ":set ruler<CR>");
        assert!(editor.relative_ruler);
        feed(&mut editor, ":set noruler<CR>");
        assert!(!editor.relative_ruler);
    }

    #[test]
    fn 知らない設定はエラーになる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set nosuch<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    // --- マクロ (§4.1) ---

    #[test]
    fn マクロに打鍵を記録して再生する() {
        let mut editor = editor_at(96.0, 96.0);

        // 「右へ2グリッドの線を描いて、下へ4グリッド移る」を記録する
        feed(&mut editor, "qa");
        assert_eq!(editor.recording_register(), Some('a'));
        feed(&mut editor, "i2l<Space><Esc>4j");
        feed(&mut editor, "q");
        assert_eq!(editor.recording_register(), None);
        assert_eq!(editor.document.object_count(), 1);

        // 再生すると同じ形がもう1つできる。打鍵の再現なので、記録の終わりに
        // カーソルが動いていたぶんだけ次の figure がずれて並ぶ。
        assert_eq!(editor.cursor(), Point::new(112.0, 128.0));
        feed(&mut editor, "@a");
        assert_eq!(editor.document.object_count(), 2);
        assert_eq!(anchors(&editor)[1], Point::new(112.0, 128.0));
    }

    #[test]
    fn カウント付きでマクロを繰り返せる() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "qa");
        feed(&mut editor, "i2l<Space><Esc>4j");
        feed(&mut editor, "q");

        feed(&mut editor, "3@a");
        assert_eq!(editor.document.object_count(), 4, "元の1つ + 3回ぶん");
        // 1回ごとに右へ2グリッド、下へ4グリッドずれて階段状に並ぶ
        assert_eq!(
            anchors(&editor),
            vec![
                Point::new(96.0, 96.0),
                Point::new(112.0, 128.0),
                Point::new(128.0, 160.0),
                Point::new(144.0, 192.0),
            ]
        );
    }

    #[test]
    fn 録画したキーに終了のqは含まれない() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "qa2lq");
        assert_eq!(editor.macros.registers[&'a'], Key::parse_seq("2l").unwrap());
    }

    #[test]
    fn マクロ再生は全体で1つのundo単位になる() {
        // vim の実測に合わせる。手で打てば打鍵ごとに戻るが、@a の再生は丸ごと1つ (§3.1)。
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "qa");
        feed(&mut editor, "i2l<Space><Esc>4j");
        feed(&mut editor, "q");
        assert_eq!(editor.document.object_count(), 1);

        feed(&mut editor, "3@a");
        assert_eq!(editor.document.object_count(), 4);

        // `u` 一回で再生ぶん3つがまとめて戻る
        feed(&mut editor, "u");
        assert_eq!(editor.document.object_count(), 1);
        // さらに戻すと記録中に描いた1本が消える
        feed(&mut editor, "u");
        assert_eq!(editor.document.object_count(), 0);
    }

    #[test]
    fn マクロのundoはredoで戻せる() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "qa");
        feed(&mut editor, "i2l<Space><Esc>4j");
        feed(&mut editor, "q");
        feed(&mut editor, "3@a");
        let after_play = anchors(&editor);

        feed(&mut editor, "u");
        assert_eq!(editor.document.object_count(), 1);
        feed(&mut editor, "<C-r>");
        assert_eq!(anchors(&editor), after_play, "再生ぶんがまとめて戻る");
    }

    #[test]
    fn 編集を起こさないマクロは履歴に積まれない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        // 移動だけのマクロ
        feed(&mut editor, "qa4lq");
        feed(&mut editor, "@a");

        // `u` は描いた線を戻す。空のマクロぶんで空振りしない
        feed(&mut editor, "u");
        assert_eq!(editor.document.object_count(), 0);
    }

    #[test]
    fn 入れ子のマクロも最外が1単位になる() {
        let mut editor = editor_at(96.0, 96.0);
        // b: 線を1本引いて右へ移る
        feed(&mut editor, "qb");
        feed(&mut editor, "i2l<Space><Esc>4l");
        feed(&mut editor, "q");
        // a: b を2回呼ぶ
        feed(&mut editor, "qa2@bq");
        assert_eq!(editor.document.object_count(), 3, "記録中に b が2回走る");

        feed(&mut editor, "@a");
        assert_eq!(editor.document.object_count(), 5);
        feed(&mut editor, "u");
        assert_eq!(editor.document.object_count(), 3, "@a 全体が1回で戻る");
    }

    #[test]
    fn 空のレジスタを再生するとエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "@z");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn レジスタ名にならない打鍵は弾く() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "q<Esc>");
        assert_eq!(editor.recording_register(), None);
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn 自分を呼ぶマクロでも止まる() {
        // `@a` を含む `a` を作ると自己再帰になる。深さで止める。
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "qa");
        feed(&mut editor, "i2l<Space><Esc>@a");
        feed(&mut editor, "q");

        feed(&mut editor, "@a");
        // 止まっていること自体が確認したい点。深さの上限まで描かれる。
        assert!(editor.document.object_count() <= MACRO_MAX_DEPTH as usize + 2);
        assert_eq!(editor.macros.depth, 0, "深さが戻っている");
    }

    #[test]
    fn マクロはモード遷移ごと再現する() {
        let mut editor = editor_at(96.0, 96.0);
        // ドローモードへの出入りを含む記録
        feed(&mut editor, "qb");
        feed(&mut editor, "i2l<Space>2j<Space><Esc>");
        feed(&mut editor, "q");
        assert_eq!(editor.mode(), Mode::Normal);

        editor.cursor = Point::new(300.0, 300.0);
        feed(&mut editor, "@b");
        assert_eq!(editor.mode(), Mode::Normal, "再生後もノーマルに戻る");
        assert_eq!(editor.document.object_count(), 2);
        assert_eq!(anchors(&editor)[1], Point::new(300.0, 300.0));
    }

    // --- コマンドラインモード (§4.4) ---

    #[test]
    fn setでグリッド幅を変えられる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set gridwidth=16<CR>");
        assert_eq!(editor.grid, 16.0);
        feed(&mut editor, "l");
        assert_eq!(editor.cursor().x % 16.0, 0.0);

        feed(&mut editor, ":set gridwidth=0<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.grid, 16.0, "不正な値では変えない");
    }

    #[test]
    fn resizeでキャンバスを変えundoで戻せる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":resize 400x300<CR>");
        assert_eq!(editor.document.canvas, Size::new(400.0, 300.0));
        feed(&mut editor, "u");
        assert_eq!(editor.document.canvas, DEFAULT_CANVAS);
    }

    #[test]
    fn コマンドラインからの数値指定変形() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, ":move 40 16<CR>");
        assert_eq!(anchors(&editor), vec![Point::new(136.0, 112.0)]);

        feed(&mut editor, "u");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)]);
    }

    #[test]
    fn 対象がなければ数値指定変形はエラーになる() {
        let mut editor = editor_at(400.0, 400.0);
        feed(&mut editor, ":move 8 8<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn コロンでコマンドラインに入り文字が溜まる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w foo.svg");
        assert_eq!(editor.mode(), Mode::Command);
        assert_eq!(editor.command_line(), "w foo.svg");
    }

    #[test]
    fn escでコマンドラインを破棄する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w foo<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert_eq!(editor.command_line(), "");
    }

    #[test]
    fn 空でbackspaceを押すとコマンドラインを抜ける() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w<BS><BS>");
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn 未知のコマンドはエラーを出す() {
        let mut editor = Editor::default();
        feed(&mut editor, ":nosuch<CR>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn 保存先未指定のwはエラーになる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn qは未保存の変更があると拒否する() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, ":q<CR>");
        assert!(!editor.should_quit());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn q強制は未保存でも終了する() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, ":q!<CR>");
        assert!(editor.should_quit());
    }

    #[test]
    fn 変更がなければqで終了する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":q<CR>");
        assert!(editor.should_quit());
    }

    #[test]
    fn wでsvgを書き出し保存先を覚える() {
        let path = std::env::temp_dir().join(format!("vink-w-{}.svg", std::process::id()));
        let _ = std::fs::remove_file(&path);

        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, &format!(":w {}<CR>", path.display()));

        assert!(editor.message().is_some_and(|m| !m.is_error));
        assert!(!editor.is_modified());
        assert_eq!(editor.document.file.as_deref(), Some(path.as_path()));

        let svg = std::fs::read_to_string(&path).unwrap();
        assert!(svg.contains("<path d=\"M80,80 L88,80 L96,80\""), "{svg}");

        // 2回目は引数なしで同じ場所に書ける
        feed(&mut editor, "il<Space><Esc>");
        feed(&mut editor, ":w<CR>");
        assert!(editor.message().is_some_and(|m| !m.is_error));
        assert_eq!(
            std::fs::read_to_string(&path)
                .unwrap()
                .matches("<path")
                .count(),
            2
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn wqは保存してから終了する() {
        let path = std::env::temp_dir().join(format!("vink-wq-{}.svg", std::process::id()));
        let _ = std::fs::remove_file(&path);

        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, &format!(":wq {}<CR>", path.display()));
        assert!(editor.should_quit());
        assert!(path.exists());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 書き出しに失敗したらwqでも終了しない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        // 存在しないディレクトリの下には書けない
        feed(&mut editor, ":wq /nonexistent-dir-for-vink/out.svg<CR>");
        assert!(!editor.should_quit());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }
}

#[cfg(test)]
mod display_option_tests {
    use super::tests::feed;
    use super::*;

    #[test]
    fn gridwidthは幅だけを変え表示は変えない() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set gridwidth=16<CR>");
        assert_eq!(editor.grid, 16.0);
        assert!(editor.show_grid, "幅を変えても線は出たまま");
    }

    #[test]
    fn 真偽の設定は3つの形を受ける() {
        // `opt` / `noopt` / `opt!` は vim と同じ形。
        for (option, read) in [
            ("grid", (|e: &Editor| e.show_grid) as fn(&Editor) -> bool),
            ("ruler", |e: &Editor| e.relative_ruler),
        ] {
            let mut editor = Editor::default();
            feed(&mut editor, &format!(":set {option}<CR>"));
            assert!(read(&editor), "{option} を on にできない");
            feed(&mut editor, &format!(":set no{option}<CR>"));
            assert!(!read(&editor), "no{option} で off にできない");
            feed(&mut editor, &format!(":set {option}!<CR>"));
            assert!(read(&editor), "{option}! で戻せない");
            feed(&mut editor, &format!(":set {option}!<CR>"));
            assert!(!read(&editor), "{option}! でもう一度切り替わらない");
        }
    }

    #[test]
    fn zrとzgで表示を切り替える() {
        let mut editor = Editor::default();
        assert!(editor.show_grid && !editor.relative_ruler, "既定の状態");

        feed(&mut editor, "zr");
        assert!(editor.relative_ruler, "zr で相対目盛りが出る");
        feed(&mut editor, "zr");
        assert!(!editor.relative_ruler, "zr でもう一度消える");

        feed(&mut editor, "zg");
        assert!(!editor.show_grid, "zg でグリッド線が消える");
        feed(&mut editor, "zg");
        assert!(editor.show_grid, "zg でもう一度出る");
    }

    #[test]
    fn 知らない設定はエラーにする() {
        for line in [":set nosuch<CR>", ":set nosuch!<CR>", ":set nosuch=1<CR>"] {
            let mut editor = Editor::default();
            feed(&mut editor, line);
            assert!(
                editor.message().is_some_and(|m| m.is_error),
                "{line} がエラーにならない"
            );
        }
    }
}

#[cfg(test)]
mod command_line_tests {
    use super::tests::feed;
    use super::*;

    #[test]
    fn 実行した行を遡れる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set ruler<CR>");
        feed(&mut editor, ":set noruler<CR>");
        feed(&mut editor, ":<Up>");
        assert_eq!(editor.command_line(), "set noruler");
        feed(&mut editor, "<Up>");
        assert_eq!(editor.command_line(), "set ruler");
        feed(&mut editor, "<Down>");
        assert_eq!(editor.command_line(), "set noruler");
    }

    #[test]
    fn ctrlpとctrlnでも遡れる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set ruler<CR>");
        feed(&mut editor, ":<C-p>");
        assert_eq!(editor.command_line(), "set ruler");
        feed(&mut editor, "<C-n>");
        assert_eq!(editor.command_line(), "", "打ちかけの行へ戻る");
    }

    #[test]
    fn 遡った行をそのまま実行できる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set ruler<CR>");
        assert!(editor.relative_ruler);
        feed(&mut editor, ":set noruler<CR>");
        assert!(!editor.relative_ruler);
        feed(&mut editor, ":<Up><Up><CR>");
        assert!(editor.relative_ruler, "遡った `:set ruler` が効く");
    }

    #[test]
    fn tabでコマンド名を補完する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":res<Tab>");
        assert_eq!(
            editor.command_line(),
            "resize",
            "1つしかなければそのまま入る"
        );
    }

    #[test]
    fn setの設定名も補完する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set gridw<Tab>");
        assert_eq!(editor.command_line(), "set gridwidth=");
    }

    #[test]
    fn ペンの設定名も補完する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set strokew<Tab>");
        assert_eq!(editor.command_line(), "set strokewidth=");
    }

    #[test]
    fn 補完候補が複数なら並べて出す() {
        let mut editor = Editor::default();
        feed(&mut editor, ":e<Tab>");
        let (candidates, at) = editor.command_candidates().expect("複数あるはず");
        assert!(candidates.len() > 1);
        assert_eq!(at, None, "1回目は一覧だけ");
        let len = candidates.len();

        feed(&mut editor, "<Tab>");
        let (candidates, at) = editor.command_candidates().unwrap();
        assert_eq!(candidates[at.expect("当たっている")], editor.command_line());
        // 逆送りもできる。先頭から戻ると末尾へ回る
        feed(&mut editor, "<S-Tab>");
        let (_, back) = editor.command_candidates().unwrap();
        assert_eq!(back, Some(len - 1));
    }

    #[test]
    fn 補完してから実行できる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":res<Tab> 400x300<CR>");
        assert_eq!(editor.document.canvas, Size::new(400.0, 300.0));
    }
}

#[cfg(test)]
mod jump_landing_tests {
    use super::tests::{editor_at, feed};
    use super::*;

    /// 変形で代表点を格子から外した図形を1つ置く。
    fn editor_with_offgrid_object() -> Editor {
        let mut editor = Editor::default();
        let mut path = BezPath::new();
        path.move_to(Point::new(96.0, 96.0));
        path.line_to(Point::new(160.0, 96.0));
        let object = editor
            .document
            .new_object(Shape::Path(path), Style::default());
        let mut layer = crate::document::Layer::new("layer0");
        layer.objects.push(object);
        editor.document.replace_layers(vec![layer]);
        // 中心まわりに回すと、始点が交点から外れる。
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "R30l<Esc>");
        editor.cursor = Point::new(8.0, 8.0);
        editor
    }

    #[test]
    fn wは代表点そのものに着地する() {
        let mut editor = editor_with_offgrid_object();
        let anchor = editor.document.object_at_z(0).unwrap().anchor();
        assert!(
            (anchor.x % DEFAULT_GRID).abs() > 1e-6,
            "前提: 代表点が格子から外れている ({anchor:?})"
        );
        feed(&mut editor, "w");
        assert!(
            (editor.cursor() - anchor).hypot() < 1e-9,
            "着地 {:?} が代表点 {anchor:?} と一致しない",
            editor.cursor()
        );
    }

    #[test]
    fn 着地した先で編集が空振りしない() {
        let mut editor = editor_with_offgrid_object();
        feed(&mut editor, "wx");
        assert_eq!(editor.document.object_count(), 0, "x が効く");
    }

    #[test]
    fn 次のhjklで格子へ戻る() {
        let mut editor = editor_with_offgrid_object();
        feed(&mut editor, "wl");
        let c = editor.cursor();
        assert!(
            (c.x % DEFAULT_GRID).abs() < 1e-9 && (c.y % DEFAULT_GRID).abs() < 1e-9,
            "hjkl のあとは交点に載る ({c:?})"
        );
    }

    #[test]
    fn 位置モーションは格子の交点に載る() {
        let mut editor = editor_at(8.0, 8.0);
        for keys in [
            "3l", "2j", "gg", "G", "0", "$", "H", "M", "L", "g0", "gm", "g$",
        ] {
            feed(&mut editor, keys);
            let c = editor.cursor();
            assert!(
                (c.x % DEFAULT_GRID).abs() < 1e-9 && (c.y % DEFAULT_GRID).abs() < 1e-9,
                "{keys} のあとが交点でない ({c:?})"
            );
        }
    }
}

/// ビュー (§4.1 の `zz` `zi` `zo`、`H` `M` `L`)。
#[cfg(test)]
mod view_tests {
    use super::tests::feed;
    use super::*;
    use crate::document::DEFAULT_CANVAS;

    /// キャンバス全体がちょうど見えている状態から始める。
    fn editor_with_view() -> Editor {
        let mut editor = Editor::default();
        editor.set_view_area(DEFAULT_CANVAS, 1.0);
        editor
    }

    /// その点が見えているか。可視範囲は閉区間として見る (端はまだ見えている)。
    fn shows(editor: &Editor, p: Point) -> bool {
        let visible = editor.view.visible();
        (visible.x0..=visible.x1).contains(&p.x) && (visible.y0..=visible.y1).contains(&p.y)
    }

    #[test]
    fn 等倍ではhmlがキャンバスの上端中央下端へ行く() {
        let mut editor = editor_with_view();
        feed(&mut editor, "H");
        assert_eq!(editor.cursor().y, 0.0);
        feed(&mut editor, "L");
        assert_eq!(editor.cursor().y, DEFAULT_CANVAS.height);
        // 中央は交点に載るまで丸められる。
        feed(&mut editor, "M");
        assert!((editor.cursor().y - DEFAULT_CANVAS.height / 2.0).abs() <= DEFAULT_GRID / 2.0);
    }

    #[test]
    fn hmlはx座標を保つ() {
        let mut editor = editor_with_view();
        feed(&mut editor, "0 8l");
        let x = editor.cursor().x;
        for keys in ["H", "M", "L"] {
            feed(&mut editor, keys);
            assert_eq!(editor.cursor().x, x, "{keys} が x を動かした");
        }
    }

    #[test]
    fn 拡大するとhとlは見えている範囲の端へ行く() {
        let mut editor = editor_with_view();
        feed(&mut editor, "zz8zi");
        let visible = editor.view.visible();
        assert!(
            visible.height() < DEFAULT_CANVAS.height,
            "拡大できていない ({visible:?})"
        );
        feed(&mut editor, "H");
        let top = editor.cursor().y;
        assert!(top > 0.0, "キャンバスの上端まで行ってしまった");
        assert!(
            (top - visible.y0).abs() <= DEFAULT_GRID,
            "見えている上端から離れている ({top} vs {visible:?})"
        );
    }

    #[test]
    fn ziとzoは倍率を1段ずつ変えカウントで段数を取る() {
        let mut editor = editor_with_view();
        feed(&mut editor, "zi");
        assert!((editor.view.zoom() - 1.25).abs() < 1e-9);
        feed(&mut editor, "zo");
        assert!((editor.view.zoom() - 1.0).abs() < 1e-9);
        feed(&mut editor, "3zi");
        assert!((editor.view.zoom() - 1.25_f64.powi(3)).abs() < 1e-9);
    }

    #[test]
    fn zzはカーソルを表示の中央へ持ってくる() {
        let mut editor = editor_with_view();
        feed(&mut editor, "8zi");
        feed(&mut editor, "0gg20l20j");
        feed(&mut editor, "zz");
        let center = editor.view.visible().center();
        let cursor = editor.cursor();
        assert!(
            (center - cursor).hypot() < 1e-6,
            "中央に来ていない ({center:?} vs {cursor:?})"
        );
    }

    #[test]
    fn 拡大中に動くと表示がカーソルを追う() {
        let mut editor = editor_with_view();
        feed(&mut editor, "0gg8zi");
        // 右へ抜けていく。ビューが追わなければ画面外に出る。
        for _ in 0..40 {
            feed(&mut editor, "5l");
            assert!(
                shows(&editor, editor.cursor()),
                "カーソルが画面外に出た ({:?} vs {:?})",
                editor.cursor(),
                editor.view.visible()
            );
        }
    }

    #[test]
    fn 等倍ではg0とgダラーがキャンバスの左端右端へ行く() {
        let mut editor = editor_with_view();
        feed(&mut editor, "g0");
        assert_eq!(editor.cursor().x, 0.0);
        feed(&mut editor, "g$");
        assert_eq!(editor.cursor().x, DEFAULT_CANVAS.width);
        // 中央は交点に載るまで丸められる。
        feed(&mut editor, "gm");
        assert!((editor.cursor().x - DEFAULT_CANVAS.width / 2.0).abs() <= DEFAULT_GRID / 2.0);
    }

    #[test]
    fn g0とgダラーはy座標を保つ() {
        let mut editor = editor_with_view();
        feed(&mut editor, "gg8j");
        let y = editor.cursor().y;
        for keys in ["g0", "gm", "g$"] {
            feed(&mut editor, keys);
            assert_eq!(editor.cursor().y, y, "{keys} が y を動かした");
        }
    }

    #[test]
    fn 拡大するとg0とgmは見えている範囲で決まる() {
        let mut editor = editor_with_view();
        feed(&mut editor, "zz8zi");
        let visible = editor.view.visible();
        assert!(visible.width() < DEFAULT_CANVAS.width, "拡大できていない");
        feed(&mut editor, "g0");
        let left = editor.cursor().x;
        assert!(left > 0.0, "キャンバスの左端まで行ってしまった");
        assert!(
            (left - visible.x0).abs() <= DEFAULT_GRID,
            "見えている左端から離れている ({left} vs {visible:?})"
        );
        feed(&mut editor, "gm");
        let middle = editor.cursor().x;
        assert!(
            (middle - visible.center().x).abs() <= DEFAULT_GRID,
            "見えている中央から離れている ({middle} vs {visible:?})"
        );
    }

    #[test]
    fn 縮小しきってもキャンバス全体が見えたままになる() {
        let mut editor = editor_with_view();
        feed(&mut editor, "20zo");
        let visible = editor.view.visible();
        assert!(
            visible.contains(Point::ZERO)
                && visible.contains(Point::new(DEFAULT_CANVAS.width, DEFAULT_CANVAS.height)),
            "キャンバスが収まっていない ({visible:?})"
        );
        // 縮小しても中央はキャンバスの中央のまま。外の余白へは寄らない。
        assert_eq!(
            visible.center(),
            Point::new(DEFAULT_CANVAS.width / 2.0, DEFAULT_CANVAS.height / 2.0)
        );
    }
}

/// ジャンプリスト (§4.1 の `<C-o>` / `<C-i>`)。
#[cfg(test)]
mod jump_list_tests {
    use super::tests::feed;
    use super::*;

    /// 端へ飛ぶモーションを1つ打つたびに、飛ぶ前の位置が積まれる。
    #[test]
    fn 大きく飛んだ位置へ戻れる() {
        let mut editor = Editor::default();
        feed(&mut editor, "gg");
        let top = editor.cursor();
        feed(&mut editor, "G");
        assert_ne!(editor.cursor(), top);
        feed(&mut editor, "<C-o>");
        assert_eq!(editor.cursor(), top, "<C-o> で飛ぶ前へ戻らない");
    }

    #[test]
    fn 戻ったあと進める() {
        let mut editor = Editor::default();
        feed(&mut editor, "gg");
        feed(&mut editor, "G");
        let bottom = editor.cursor();
        feed(&mut editor, "<C-o>");
        feed(&mut editor, "<C-i>");
        assert_eq!(editor.cursor(), bottom, "<C-i> で戻れない");
    }

    #[test]
    fn hjklは積まない() {
        let mut editor = Editor::default();
        feed(&mut editor, "gg");
        let top = editor.cursor();
        feed(&mut editor, "G");
        feed(&mut editor, "5l3k");
        feed(&mut editor, "<C-o>");
        assert_eq!(editor.cursor(), top, "hjkl が履歴に混ざっている");
    }

    #[test]
    fn カウントでまとめて戻れる() {
        let mut editor = Editor::default();
        feed(&mut editor, "gg");
        let top = editor.cursor();
        feed(&mut editor, "G0$");
        feed(&mut editor, "3<C-o>");
        assert_eq!(editor.cursor(), top);
    }

    #[test]
    fn 履歴の端では動かず知らせる() {
        let mut editor = Editor::default();
        let start = editor.cursor();
        feed(&mut editor, "<C-o>");
        assert_eq!(editor.cursor(), start);
        assert!(editor.message().is_some_and(|m| m.is_error));
        feed(&mut editor, "G");
        feed(&mut editor, "<C-i>");
        assert!(
            editor.message().is_some_and(|m| m.is_error),
            "先頭で <C-i> は空振りする"
        );
    }

    #[test]
    fn 戻ってから飛ぶと先の履歴は捨てられる() {
        let mut editor = Editor::default();
        feed(&mut editor, "gg");
        let top = editor.cursor();
        feed(&mut editor, "G");
        feed(&mut editor, "<C-o>");
        // ここから別の場所へ飛ぶと、`G` の位置は履歴から外れる。
        feed(&mut editor, "$");
        let branched = editor.cursor();
        feed(&mut editor, "<C-i>");
        assert_eq!(editor.cursor(), branched, "捨てたはずの先へ進んでしまった");
        feed(&mut editor, "<C-o>");
        assert_eq!(editor.cursor(), top);
    }

    #[test]
    fn 履歴は上限で打ち切られる() {
        let mut editor = Editor::default();
        // 上限を超えて往復する。古いものから落ちるだけで、破綻はしない。
        for _ in 0..JUMP_LIST_LIMIT + 20 {
            feed(&mut editor, "gg");
            feed(&mut editor, "G");
        }
        assert!(editor.jumps.entries.len() <= JUMP_LIST_LIMIT);
        for _ in 0..JUMP_LIST_LIMIT + 20 {
            feed(&mut editor, "<C-o>");
        }
    }
}
