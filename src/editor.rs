//! エディタの状態と、確定コマンドの適用。
//!
//! モードごとの状態 (作図中のパス、コマンドラインの入力) もここが持つ。
//! 選択集合 (§3.2) と undoツリー (§3.1) は M3 で足す。

use std::path::PathBuf;

use vello::kurbo::{BezPath, Line, PathEl, Point};

use crate::document::{Document, Shape, Style};
use crate::input::key::{Key, KeyCode};
use crate::input::{Command, Motion, Outcome, Parser, SimpleAction};
use crate::mode::Mode;
use crate::svg;

/// グリッド幅の既定値 (§3.3)。`:set grid=N` で変更する (M4)。
pub const DEFAULT_GRID: f64 = 8.0;

/// ステータスラインに出す一時的な通知。
///
/// 本文を英字に限っているのは、同梱フォント (DejaVu Sans Mono) に CJK が
/// 入っていないため。日本語を出すには別のフォント調達が要る (§9)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub is_error: bool,
}

/// ドローモード中だけ存在する状態 (§4.2、頂点方式)。
///
/// hjkl は移動だけで線を確定せず、`Space` を押した位置が頂点になる。
/// 繋がった1本のパスが1オブジェクトなので、パスのサブパスは常に1つ
/// (先頭の `MoveTo` 1つと、それに続く `LineTo` の列)。
#[derive(Debug, Clone)]
struct DrawState {
    /// 確定済みの頂点列。確定するまでドキュメントには入らない。
    /// 始点を `Backspace` で消した直後だけ空になる。
    path: BezPath,
}

pub struct Editor {
    pub mode: Mode,
    pub document: Document,
    /// スナップ用グリッドの幅 (§3.3)。
    pub grid: f64,
    /// カーソル位置。キャンバス座標で、常にグリッド交点上にある (§3.2)。
    cursor: Point,
    /// 入力の状態機械 (§5)。
    pub parser: Parser,
    draw: Option<DrawState>,
    /// コマンドラインモードで入力中の文字列 (`:` は含まない)。
    command_line: String,
    message: Option<Message>,
    quit: bool,
}

impl Default for Editor {
    fn default() -> Self {
        let document = Document::default();
        let cursor = Point::new(document.canvas.width / 2.0, document.canvas.height / 2.0);
        let mut editor = Self {
            mode: Mode::Normal,
            document,
            grid: DEFAULT_GRID,
            cursor,
            parser: Parser::default(),
            draw: None,
            command_line: String::new(),
            message: None,
            quit: false,
        };
        // キャンバス中央から始める。仕様に定めがないので暫定 (§9)。
        editor.cursor = editor.clamp_to_grid(cursor);
        editor
    }
}

impl Editor {
    pub fn cursor(&self) -> Point {
        self.cursor
    }

    pub fn message(&self) -> Option<&Message> {
        self.message.as_ref()
    }

    /// コマンドラインモードで入力中の文字列。
    pub fn command_line(&self) -> &str {
        &self.command_line
    }

    /// 作図中のパス。確定前なので、描画はするがドキュメントには入っていない。
    pub fn drawing_path(&self) -> Option<&BezPath> {
        self.draw.as_ref().map(|d| &d.path)
    }

    /// ラバーバンド (最後の頂点からカーソルへの未確定の線)。ドローモード中のみ。
    pub fn preview_line(&self) -> Option<Line> {
        let draw = self.draw.as_ref()?;
        let last = current_point(&draw.path)?;
        (last != self.cursor).then(|| Line::new(last, self.cursor))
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
        if self.mode == Mode::Command {
            self.feed_command_line(key);
            return;
        }
        let mode = self.mode;
        if let Outcome::Command(command) = self.parser.feed(key, mode) {
            self.apply(command);
        }
    }

    /// 確定したコマンドを適用する。
    pub fn apply(&mut self, command: Command) {
        match command {
            Command::Move(motion) => self.move_cursor(motion),
            Command::Simple(action) => self.apply_simple(action),
            // オペレータは対象となるオブジェクトモデルの操作が要るので M3。
            Command::Apply { .. } => {}
        }
    }

    fn apply_simple(&mut self, action: SimpleAction) {
        match action {
            SimpleAction::EnterMode(Mode::Draw) => self.start_path(),
            SimpleAction::EnterMode(Mode::Command) => {
                self.mode = Mode::Command;
                self.command_line.clear();
            }
            SimpleAction::EnterMode(_) => {}
            SimpleAction::PlaceVertex => self.place_vertex(),
            SimpleAction::UndoVertex => self.undo_vertex(),
            SimpleAction::FinishPath => self.finish_path(),
            SimpleAction::FinishAndContinue => self.finish_and_continue(),
            // undo/redo・ペースト・削除・ドットリピートは M3 以降。
            SimpleAction::Undo
            | SimpleAction::Redo
            | SimpleAction::DeleteUnderCursor
            | SimpleAction::Paste { .. }
            | SimpleAction::Repeat => {}
        }
    }

    // --- ドローモード (§4.2、頂点方式) ---

    /// `i` — カーソル位置を始点として新規パスを開始する。
    fn start_path(&mut self) {
        self.mode = Mode::Draw;
        let mut path = BezPath::new();
        path.move_to(self.cursor);
        self.draw = Some(DrawState { path });
    }

    /// `Space` — カーソル位置に頂点を打ち、直前の頂点と直線で結ぶ。
    fn place_vertex(&mut self) {
        let Some(draw) = self.draw.as_mut() else {
            return;
        };
        match current_point(&draw.path) {
            // 始点を消した後の打ち直し。ここが新しい始点になる。
            None => draw.path.move_to(self.cursor),
            Some(last) if last != self.cursor => draw.path.line_to(self.cursor),
            // 直前の頂点と同じ位置。長さ0の線は作らない。
            Some(_) => {}
        }
    }

    /// `Backspace` — 直前の頂点を取り消す。カーソルは動かさない。
    ///
    /// ラバーバンドが1つ前の頂点から張り直されるだけなので、打ち損じた頂点を
    /// 消してもカーソル位置 (次に打ちたい場所) は失われない。
    fn undo_vertex(&mut self) {
        if let Some(draw) = self.draw.as_mut() {
            draw.path.pop();
        }
    }

    /// 確定処理の本体。頂点を結ぶ線が1本以上あればオブジェクトにする。
    ///
    /// 最後の頂点からカーソルまでの未確定区間 (ラバーバンド) は、打っていない
    /// 以上ここで捨てられる。線を1本も打たずに終えた場合は何も作らない。
    fn commit_path(&mut self) {
        let Some(draw) = self.draw.take() else {
            return;
        };
        if draw
            .path
            .elements()
            .iter()
            .any(|el| matches!(el, PathEl::LineTo(_)))
        {
            self.document
                .insert(Shape::Path(draw.path), Style::default());
        }
    }

    /// `ESC` — パスを確定してノーマルモードへ戻る。
    fn finish_path(&mut self) {
        self.commit_path();
        self.mode = Mode::Normal;
    }

    /// `Enter` — パスを確定し、ドローモードに留まってカーソル位置から次のパスを始める。
    ///
    /// まだ線を打っていない場合は何も確定されず、始点を置き直すだけになる。
    fn finish_and_continue(&mut self) {
        self.commit_path();
        self.start_path();
    }

    // --- コマンドラインモード (§4.4) ---

    fn feed_command_line(&mut self, key: Key) {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.command_line.clear();
            }
            KeyCode::Enter => {
                let line = std::mem::take(&mut self.command_line);
                self.mode = Mode::Normal;
                self.execute(&line);
            }
            KeyCode::Backspace => {
                // 空の状態でさらに消すと、コマンドライン自体を抜ける (vim と同じ)。
                if self.command_line.pop().is_none() {
                    self.mode = Mode::Normal;
                }
            }
            KeyCode::Char(c) if !key.ctrl => self.command_line.push(c),
            _ => {}
        }
    }

    /// コマンドラインの内容を実行する。
    ///
    /// M2 で実装するのはファイルの書き出しと終了だけ。`:e` は M6、
    /// `:set` `:resize` と数値指定変形は M4。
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
                self.document.mark_saved();
                true
            }
            Err(error) => {
                self.report_error(format!("write failed: {error}"));
                false
            }
        }
    }

    fn request_quit(&mut self, force: bool) {
        if !force && self.document.is_modified() {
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
    fn move_cursor(&mut self, motion: Motion) {
        let step = |count: u32| f64::from(count) * self.grid;
        let canvas = self.document.canvas;
        let from = self.cursor;
        let target = match motion {
            Motion::Left(n) => Point::new(from.x - step(n), from.y),
            Motion::Right(n) => Point::new(from.x + step(n), from.y),
            Motion::Up(n) => Point::new(from.x, from.y - step(n)),
            Motion::Down(n) => Point::new(from.x, from.y + step(n)),
            // 縦の端は x を、横の端は y を保つ。4つで軸対称の組になる。
            // キャンバスの角へは `gg0` / `G$` のように2つ重ねて届く。
            Motion::ColumnStart => Point::new(from.x, 0.0),
            Motion::ColumnEnd => Point::new(from.x, canvas.height),
            Motion::LineStart => Point::new(0.0, from.y),
            Motion::LineEnd => Point::new(canvas.width, from.y),
            // オブジェクト間ジャンプは M3。
            Motion::NextObject(_) | Motion::PrevObject(_) => return,
        };
        self.cursor = self.clamp_to_grid(target);
    }

    /// キャンバス内に収めたうえでグリッド交点に載せる。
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
}

/// パスの現在位置 (最後の要素の終点)。
fn current_point(path: &BezPath) -> Option<Point> {
    match path.elements().last()? {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => Some(*p),
        PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => Some(*p),
        PathEl::ClosePath => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::key::Key;
    use vello::kurbo::Size;

    fn editor_at(x: f64, y: f64) -> Editor {
        Editor {
            cursor: Point::new(x, y),
            ..Editor::default()
        }
    }

    /// vim風記法の文字列を順に食わせる。
    fn feed(editor: &mut Editor, keys: &str) {
        for key in Key::parse_seq(keys).unwrap() {
            editor.feed_key(key);
        }
    }

    fn path_of(editor: &Editor) -> Vec<PathEl> {
        editor.drawing_path().unwrap().elements().to_vec()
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
        let Shape::Path(path) = &editor.document.layers()[0].objects[index].shape;
        path.elements().to_vec()
    }

    #[test]
    fn iでドローモードに入り始点が置かれる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i");
        assert_eq!(editor.mode, Mode::Draw);
        assert_eq!(
            path_of(&editor),
            vec![PathEl::MoveTo(Point::new(80.0, 80.0))]
        );
        // カーソルが始点に重なっている間はラバーバンドも無い
        assert_eq!(editor.preview_line(), None);
    }

    #[test]
    fn 移動だけでは線を確定しない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l2j");
        assert_eq!(
            path_of(&editor),
            vec![PathEl::MoveTo(Point::new(80.0, 80.0))]
        );
        // 始点からカーソルまでラバーバンドが張られる
        assert_eq!(
            editor.preview_line(),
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
        assert_eq!(editor.preview_line(), None);
    }

    #[test]
    fn 同じ位置に頂点を打っても長さ0の線を作らない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i<Space><Space>");
        assert_eq!(
            path_of(&editor),
            vec![PathEl::MoveTo(Point::new(80.0, 80.0))]
        );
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
            editor.preview_line(),
            Some(Line::new((104.0, 80.0), (104.0, 104.0)))
        );
    }

    #[test]
    fn backspaceで始点まで消しても打ち直せる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<BS><BS>");
        assert!(path_of(&editor).is_empty());
        assert_eq!(editor.preview_line(), None);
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
        assert_eq!(editor.mode, Mode::Normal);
        assert!(editor.drawing_path().is_none());
        assert_eq!(editor.document.object_count(), 1);
        assert!(editor.document.is_modified());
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
        assert!(!editor.document.is_modified());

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
        assert_eq!(editor.mode, Mode::Draw);
        assert_eq!(editor.document.object_count(), 0);
        assert_eq!(
            path_of(&editor),
            vec![PathEl::MoveTo(Point::new(104.0, 80.0))]
        );
    }

    #[test]
    fn 確定後はノーマルモードのモーションが効く() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space><Esc>gg");
        assert_eq!(editor.cursor(), Point::new(88.0, 0.0));
        assert_eq!(editor.document.object_count(), 1);
    }

    // --- コマンドラインモード (§4.4) ---

    #[test]
    fn コロンでコマンドラインに入り文字が溜まる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w foo.svg");
        assert_eq!(editor.mode, Mode::Command);
        assert_eq!(editor.command_line(), "w foo.svg");
    }

    #[test]
    fn escでコマンドラインを破棄する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w foo<Esc>");
        assert_eq!(editor.mode, Mode::Normal);
        assert_eq!(editor.command_line(), "");
    }

    #[test]
    fn 空でbackspaceを押すとコマンドラインを抜ける() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w<BS><BS>");
        assert_eq!(editor.mode, Mode::Normal);
    }

    #[test]
    fn 未知のコマンドはエラーを出す() {
        let mut editor = Editor::default();
        feed(&mut editor, ":nosuch<CR>");
        assert_eq!(editor.mode, Mode::Normal);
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
        assert!(!editor.document.is_modified());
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
