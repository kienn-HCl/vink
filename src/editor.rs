//! エディタの状態と、確定コマンドの適用。
//!
//! モードごとの状態 (作図中のパス、コマンドラインの入力) もここが持つ。
//! 選択集合 (§3.2) と undoツリー (§3.1) は M3 で足す。

use std::ops::Range;
use std::path::PathBuf;

use vello::kurbo::{BezPath, Line, PathEl, Point};

use crate::document::{Document, Object, ObjectId, Placement, Shape, Style, ZIndex};
use crate::history::{Command as EditCommand, CommandKind, History};
use crate::input::key::{Key, KeyCode};
use crate::input::{Command, Motion, Operator, Outcome, Parser, PasteHandle, SimpleAction, Target};
use crate::mode::Mode;
use crate::svg;

/// グリッド幅の既定値 (§3.3)。`:set grid=N` で変更する (M4)。
pub const DEFAULT_GRID: f64 = 8.0;

/// カーソル直下と判定する許容半径。グリッド1つぶん (§9)。
///
/// カーソルは常にグリッド交点にあるので、隣の交点まで届かない範囲に限っている。
/// これより広くすると、隣の交点に乗っているつもりの線まで拾ってしまう。
pub const HIT_RADIUS: f64 = DEFAULT_GRID;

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
    /// undoツリー (§3.1)。ドキュメントへの編集はすべてここを通す。
    history: History,
    /// 選択集合 (§3.2)。カーソルとは別に保持する。ビジュアルモード (M4) が埋める。
    selection: Vec<ObjectId>,
    register: Option<Register>,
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
            history: History::default(),
            selection: Vec::new(),
            register: None,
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
            Command::Apply { operator, target } => self.apply_operator(operator, target),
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
            SimpleAction::Undo => self.undo(),
            SimpleAction::Redo => self.redo(),
            SimpleAction::DeleteUnderCursor => self.delete_under_cursor(),
            SimpleAction::Paste(handle) => self.paste(handle),
            // ドットリピートは M5。
            SimpleAction::Repeat => {}
        }
    }

    // --- オブジェクトを対象に取る操作 (§3.2, §4.1) ---

    /// カーソル直下のオブジェクト。複数あればカーソルに近いほう、
    /// 同距離なら z順で上のものを採る。
    fn object_under_cursor(&self) -> Option<ZIndex> {
        let mut best: Option<(ZIndex, f64)> = None;
        for (z, object) in self.document.objects_in_z_order().enumerate() {
            let distance = object.distance_to(self.cursor);
            if distance > HIT_RADIUS {
                continue;
            }
            // `<=` にしてあるので、同距離なら後ろ (z順で上) が勝つ。
            if best.is_none_or(|(_, best_distance)| distance <= best_distance) {
                best = Some((z, distance));
            }
        }
        best.map(|(z, _)| z)
    }

    /// `w` / `b` の飛び先。
    ///
    /// カーソルがオブジェクトに乗っていれば、そこを起点に数える。
    /// 乗っていなければ `w` は先頭から、`b` は末尾から数える。
    fn jump_target(&self, forward: bool, count: u32) -> Option<ZIndex> {
        let len = self.document.object_count();
        if len == 0 {
            return None;
        }
        let count = count.max(1) as usize;
        let under = self.object_under_cursor();
        Some(if forward {
            let start = under.map_or(0, |z| z + 1);
            (start + count - 1).min(len - 1)
        } else {
            under.unwrap_or(len).saturating_sub(count)
        })
    }

    /// オペレータがモーションで指す対象の範囲。
    ///
    /// `dw` は「次のオブジェクトを削除」、`d3w` なら次の3つ (§4.1)。
    /// hjkl のような位置モーションは対象を作らない。2D では「カーソルからそこまで」が
    /// 何を含むのか決まっていないため (§9)。
    fn motion_range(&self, motion: Motion) -> Option<Range<ZIndex>> {
        let len = self.document.object_count();
        if len == 0 {
            return None;
        }
        let under = self.object_under_cursor();
        let range = match motion {
            Motion::NextObject(count) => {
                let start = under.map_or(0, |z| z + 1);
                start..(start + count.max(1) as usize).min(len)
            }
            Motion::PrevObject(count) => {
                let end = under.unwrap_or(len);
                end.saturating_sub(count.max(1) as usize)..end
            }
            _ => return None,
        };
        (range.start < range.end).then_some(range)
    }

    /// オペレータの対象を z順の位置で返す。
    ///
    /// 選択集合が空なら、カーソル直下を暗黙の対象にする (§3.2)。
    /// 結果は z順に整えて返す。ヤンクした並びがそのままレジスタの並びになるため。
    fn resolve_target(&self, target: Target) -> Vec<ZIndex> {
        let mut targets = self.collect_target(target);
        targets.sort_unstable();
        targets.dedup();
        targets
    }

    fn collect_target(&self, target: Target) -> Vec<ZIndex> {
        match target {
            Target::Motion(motion) => self
                .motion_range(motion)
                .map(Vec::from_iter)
                .unwrap_or_default(),
            Target::Selection => {
                if self.selection.is_empty() {
                    self.object_under_cursor().into_iter().collect()
                } else {
                    self.selection
                        .iter()
                        .filter_map(|&id| self.document.z_of(id))
                        .collect()
                }
            }
        }
    }

    fn apply_operator(&mut self, operator: Operator, target: Target) {
        let targets = self.resolve_target(target);
        if targets.is_empty() {
            return;
        }
        match operator {
            Operator::Delete => self.delete_at(&targets),
            Operator::Yank => self.yank_at(&targets),
            // 変形系は数値の指定方法込みで M4。
            Operator::Move | Operator::Scale | Operator::Rotate => {}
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
        self.selection.clear();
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

    /// `x` — カーソル直下のオブジェクトを削除する (`d` の短縮 / §4.1)。
    fn delete_under_cursor(&mut self) {
        if let Some(z) = self.object_under_cursor() {
            self.delete_at(&[z]);
        }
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

    // --- undo / redo (§3.1) ---

    fn undo(&mut self) {
        self.selection.clear();
        if !self.history.undo(&mut self.document) {
            self.report_info("already at oldest change");
        }
    }

    fn redo(&mut self) {
        self.selection.clear();
        if !self.history.redo(&mut self.document) {
            self.report_info("already at newest change");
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
            let object = self
                .document
                .new_object(Shape::Path(draw.path), Style::default());
            let placement = self.document.append_placement(object);
            self.history.push(
                EditCommand::new(CommandKind::Insert(vec![placement])),
                &mut self.document,
            );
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
            // オブジェクトへのジャンプ。飛び先は代表点 = バウンディングボックス中心 (§4.1)。
            Motion::NextObject(count) | Motion::PrevObject(count) => {
                let forward = matches!(motion, Motion::NextObject(_));
                let Some(z) = self.jump_target(forward, count) else {
                    return;
                };
                match self.document.object_at_z(z) {
                    Some(object) => object.anchor(),
                    None => return,
                }
            }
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

    // --- オブジェクトを対象に取る操作 (§3.2, §4.1) ---

    #[test]
    fn カーソル直下のオブジェクトを判定する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        assert_eq!(editor.object_under_cursor(), Some(0));

        // 線から HIT_RADIUS を超えて離れると外れる
        editor.cursor = Point::new(96.0, 96.0 + HIT_RADIUS * 2.0);
        assert_eq!(editor.object_under_cursor(), None);
        // 半径ぎりぎりなら拾う
        editor.cursor = Point::new(96.0, 96.0 + HIT_RADIUS);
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
    fn 位置モーションはオペレータの対象を作らない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        feed(&mut editor, "dj");
        assert_eq!(editor.document.object_count(), 1, "dj では消えない");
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
