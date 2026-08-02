//! エディタの状態と、確定コマンドの適用。
//!
//! モードごとの状態 (作図中のパス、コマンドラインの入力) もここが持つ。
//! 選択集合 (§3.2) と undoツリー (§3.1) は M3 で足す。

use std::path::PathBuf;

use vello::kurbo::{BezPath, PathEl, Point};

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

/// ドローモード中だけ存在する状態 (§4.2)。
#[derive(Debug, Clone)]
struct DrawState {
    /// 作図中のパス。確定するまでドキュメントには入らない。
    path: BezPath,
    /// ペンが下りているか。上がっている間は移動のみ。
    pen_down: bool,
    /// 次のセグメントの前に `MoveTo` が要るか。
    ///
    /// パスの開始直後と、ペンを上げてから下ろした直後に立つ。SVG のサブパスと
    /// ペンの上げ下げが対応する。
    needs_move: bool,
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

    /// 作図中ならペンが下りているか。ドローモードでなければ `None`。
    pub fn pen_down(&self) -> Option<bool> {
        self.draw.as_ref().map(|d| d.pen_down)
    }

    /// 作図中のパス。確定前なので、描画はするがドキュメントには入っていない。
    pub fn drawing_path(&self) -> Option<&BezPath> {
        self.draw.as_ref().map(|d| &d.path)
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
            SimpleAction::TogglePen => self.toggle_pen(),
            SimpleAction::UndoSegment => self.undo_segment(),
            SimpleAction::FinishPath => self.finish_path(),
            // undo/redo・ペースト・削除・ドットリピートは M3 以降。
            SimpleAction::Undo
            | SimpleAction::Redo
            | SimpleAction::DeleteUnderCursor
            | SimpleAction::Paste { .. }
            | SimpleAction::Repeat => {}
        }
    }

    // --- ドローモード (§4.2) ---

    /// `i` — カーソル位置から新規パスを開始する。
    fn start_path(&mut self) {
        self.mode = Mode::Draw;
        self.draw = Some(DrawState {
            path: BezPath::new(),
            pen_down: true,
            needs_move: true,
        });
    }

    /// `Space` — ペンの上げ下げ。下ろした位置から新しいサブパスが始まる。
    fn toggle_pen(&mut self) {
        if let Some(draw) = self.draw.as_mut() {
            draw.pen_down = !draw.pen_down;
            if draw.pen_down {
                draw.needs_move = true;
            }
        }
    }

    /// `Backspace` — 直前のセグメントを取り消し、カーソルをその始点へ戻す。
    fn undo_segment(&mut self) {
        let Some(draw) = self.draw.as_mut() else {
            return;
        };
        draw.path.pop();
        let point = current_point(&draw.path);
        draw.needs_move = point.is_none();
        if let Some(point) = point {
            self.cursor = point;
        }
    }

    /// `ESC` — パスを確定してノーマルモードへ戻る。
    ///
    /// 線を1本も引かずに抜けた場合は、空のオブジェクトを作らずに捨てる。
    fn finish_path(&mut self) {
        self.mode = Mode::Normal;
        let Some(draw) = self.draw.take() else {
            return;
        };
        if draw
            .path
            .elements()
            .iter()
            .any(|el| !matches!(el, PathEl::MoveTo(_)))
        {
            self.document
                .insert(Shape::Path(draw.path), Style::default());
        }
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
        let to = self.clamp_to_grid(target);
        self.cursor = to;

        // ドローモードでは、移動がそのまま直線セグメントになる (§4.2)。
        if let Some(draw) = self.draw.as_mut()
            && draw.pen_down
            && to != from
        {
            if draw.needs_move {
                draw.path.move_to(from);
                draw.needs_move = false;
            }
            draw.path.line_to(to);
        }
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

    // --- ドローモード (§4.2) ---

    #[test]
    fn iでドローモードに入りペンが下りている() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i");
        assert_eq!(editor.mode, Mode::Draw);
        assert_eq!(editor.pen_down(), Some(true));
        // 押しただけでは点も打たない
        assert!(path_of(&editor).is_empty());
    }

    #[test]
    fn hjklで直線セグメントを引く() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "ill");
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(88.0, 80.0)),
                PathEl::LineTo(Point::new(96.0, 80.0)),
            ]
        );
    }

    #[test]
    fn カウント付きの移動は1本のセグメントになる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i3l");
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(104.0, 80.0)),
            ]
        );
    }

    #[test]
    fn ペンを上げると移動だけになる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>ll");
        assert_eq!(editor.pen_down(), Some(false));
        assert_eq!(editor.cursor(), Point::new(104.0, 80.0));
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(88.0, 80.0)),
            ]
        );
    }

    #[test]
    fn ペンを下ろし直すと新しいサブパスが始まる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space>l");
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(88.0, 80.0)),
                // ペンを上げている間に 96 まで移動し、そこから引き直す
                PathEl::MoveTo(Point::new(96.0, 80.0)),
                PathEl::LineTo(Point::new(104.0, 80.0)),
            ]
        );
    }

    #[test]
    fn キャンバス端で動けないときはセグメントを作らない() {
        let mut editor = editor_at(0.0, 0.0);
        feed(&mut editor, "ihhh");
        assert!(path_of(&editor).is_empty());
    }

    #[test]
    fn backspaceで直前のセグメントを取り消す() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "ill");
        feed(&mut editor, "<BS>");
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(88.0, 80.0)),
            ]
        );
        // カーソルもセグメントの始点へ戻る
        assert_eq!(editor.cursor(), Point::new(88.0, 80.0));
    }

    #[test]
    fn backspaceで空になっても壊れない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<BS><BS><BS>");
        assert!(path_of(&editor).is_empty());
        // 空にしてから引き直せる
        feed(&mut editor, "l");
        assert_eq!(
            path_of(&editor),
            vec![
                PathEl::MoveTo(Point::new(80.0, 80.0)),
                PathEl::LineTo(Point::new(88.0, 80.0)),
            ]
        );
    }

    #[test]
    fn escでパスが確定してノーマルへ戻る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "ill<Esc>");
        assert_eq!(editor.mode, Mode::Normal);
        assert!(editor.drawing_path().is_none());
        assert_eq!(editor.document.object_count(), 1);
        assert!(editor.document.is_modified());
    }

    #[test]
    fn 線を引かずに抜けてもオブジェクトを作らない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i<Esc>");
        assert_eq!(editor.document.object_count(), 0);
        assert!(!editor.document.is_modified());

        // 移動だけしてペンを下ろさなかった場合も同じ
        feed(&mut editor, "i<Space>ll<Esc>");
        assert_eq!(editor.document.object_count(), 0);
    }

    #[test]
    fn 確定後はノーマルモードのモーションが効く() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "ill<Esc>gg");
        assert_eq!(editor.cursor(), Point::new(96.0, 0.0));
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
        feed(&mut editor, "ill<Esc>");
        feed(&mut editor, ":q<CR>");
        assert!(!editor.should_quit());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn q強制は未保存でも終了する() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "ill<Esc>");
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
        feed(&mut editor, "ill<Esc>");
        feed(&mut editor, &format!(":w {}<CR>", path.display()));

        assert!(editor.message().is_some_and(|m| !m.is_error));
        assert!(!editor.document.is_modified());
        assert_eq!(editor.document.file.as_deref(), Some(path.as_path()));

        let svg = std::fs::read_to_string(&path).unwrap();
        assert!(svg.contains("<path d=\"M80,80 L88,80 L96,80\""), "{svg}");

        // 2回目は引数なしで同じ場所に書ける
        feed(&mut editor, "il<Esc>");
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
        feed(&mut editor, "ill<Esc>");
        feed(&mut editor, &format!(":wq {}<CR>", path.display()));
        assert!(editor.should_quit());
        assert!(path.exists());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 書き出しに失敗したらwqでも終了しない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "ill<Esc>");
        // 存在しないディレクトリの下には書けない
        feed(&mut editor, ":wq /nonexistent-dir-for-vink/out.svg<CR>");
        assert!(!editor.should_quit());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }
}
