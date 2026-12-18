//! 文字を打つモード (M13)。`t` でカーソルの位置から新しい文字を打つ。
//!
//! キーマップを引かず、打鍵を字として受ける (コマンドラインと同じ)。`Enter` は同じ文字の中の
//! 改行、`ESC` で確定してノーマルへ戻る。文字の上で `t` を押しても、既にある文字には入らず
//! 新しい文字を始める (ずらして重ねられるように)。

use super::*;
use crate::document::Text;
use crate::text;

/// 文字を打っているあいだだけ存在する状態。確定するまでドキュメントには入れない。
#[derive(Debug, Clone)]
pub(super) struct TypingState {
    /// 1行目のベースラインの左端。`t` を押したときのカーソル。
    origin: Point,
    /// 打った文字。改行を含みうる。
    content: String,
    /// 打つ位置 (`content` のバイト位置。常に字の境目)。
    caret: usize,
    /// IME で変換中の文字列。打つ位置に下線つきで出すだけで、`content` には入れない。
    preedit: String,
}

impl TypingState {
    fn new(origin: Point) -> Self {
        Self {
            origin,
            content: String::new(),
            caret: 0,
            preedit: String::new(),
        }
    }

    fn insert(&mut self, text: &str) {
        self.content.insert_str(self.caret, text);
        self.caret += text.len();
    }

    /// 打つ位置の手前の1字を消す。
    fn backspace(&mut self) {
        if let Some(c) = self.content[..self.caret].chars().next_back() {
            self.caret -= c.len_utf8();
            self.content.remove(self.caret);
        }
    }

    fn left(&mut self) {
        if let Some(c) = self.content[..self.caret].chars().next_back() {
            self.caret -= c.len_utf8();
        }
    }

    fn right(&mut self) {
        if let Some(c) = self.content[self.caret..].chars().next() {
            self.caret += c.len_utf8();
        }
    }
}

/// 打っている途中の文字の見た目 (描画用)。座標はどれも文字の座標 (1行目のベースラインの左端が原点)。
#[derive(Debug, Clone)]
pub struct TypingPreview {
    /// 変換中の文字列を打つ位置に差し込んだ文字。
    pub text: Text,
    pub style: Style,
    /// 打つ位置。x とベースラインの y。変換中なら変換中の文字列の後ろ。
    pub caret: Point,
    /// 変換中の文字列の範囲 (x の始まりと終わり、ベースラインの y)。無ければ `None`。
    pub preedit: Option<(f64, f64, f64)>,
}

impl Editor {
    fn typing(&self) -> Option<&TypingState> {
        match &self.state {
            ModeState::Text(typing) => Some(typing),
            _ => None,
        }
    }

    fn typing_mut(&mut self) -> Option<&mut TypingState> {
        match &mut self.state {
            ModeState::Text(typing) => Some(typing),
            _ => None,
        }
    }

    /// 文字のペンのスタイル。色はペンの塗りで、塗りが無ければ線の色を塗りに回す。
    ///
    /// 文字は塗りで読むもので、線のペンのまま縁取りにすると細い線で字の輪郭だけが出て
    /// 読みにくいため。線は付けない (`:stroke` で後から付けられる)。
    pub(super) fn text_pen(&self) -> Style {
        let pen = self.default_style;
        Style {
            fill: pen.fill.or(pen.stroke),
            stroke: None,
            stroke_width: pen.stroke_width,
        }
    }

    /// 文字のペンで `origin` に文字を置く。1回の undo 単位。
    pub(super) fn place_text(&mut self, origin: Point, content: String) {
        let shape = Shape::Text(Text::at(
            origin,
            content,
            self.text_font.clone(),
            self.text_size,
        ));
        let object = self.document.new_object(shape, self.text_pen());
        let placements = self.document.append_placements(vec![Node::Object(object)]);
        self.history.push(
            EditCommand::new(CommandKind::Insert(placements)),
            &mut self.document,
        );
    }

    /// `t` — カーソルの位置から新しい文字を打ち始める。
    pub(super) fn start_typing(&mut self) {
        if matches!(self.state, ModeState::Normal) {
            self.state = ModeState::Text(TypingState::new(self.cursor));
        }
    }

    /// 文字を打っているあいだの1打鍵。
    pub(super) fn feed_typing(&mut self, key: Key) -> RunResult {
        let Some(typing) = self.typing_mut() else {
            return DONE;
        };
        match (key.code, key.ctrl) {
            (KeyCode::Esc, _) => self.finish_typing(),
            (KeyCode::Enter, _) => typing.insert("\n"),
            (KeyCode::Backspace, _) => typing.backspace(),
            (KeyCode::Left, _) => typing.left(),
            (KeyCode::Right, _) => typing.right(),
            (KeyCode::Char(c), false) => typing.insert(c.encode_utf8(&mut [0; 4])),
            // Tab や Ctrl つきのキーは字にしない。
            _ => {}
        }
        DONE
    }

    /// IME で確定した文字列 (M13)。
    pub(super) fn type_text(&mut self, text: &str) {
        if let Some(typing) = self.typing_mut() {
            typing.insert(text);
        }
    }

    pub(super) fn set_typing_preedit(&mut self, text: &str) {
        if let Some(typing) = self.typing_mut() {
            text.clone_into(&mut typing.preedit);
        }
    }

    /// `ESC` — 打った文字をドキュメントへ入れてノーマルへ戻る。何も打っていなければ何も置かない。
    fn finish_typing(&mut self) {
        let ModeState::Text(typing) = std::mem::replace(&mut self.state, ModeState::Normal) else {
            return;
        };
        if !typing.content.is_empty() {
            self.place_text(typing.origin, typing.content);
        }
    }

    /// 打っている途中の文字の見た目。文字を打つモードでなければ `None`。
    pub fn typing_preview(&self) -> Option<TypingPreview> {
        let typing = self.typing()?;
        let (before, after) = typing.content.split_at(typing.caret);
        let shown = format!("{before}{}{after}", typing.preedit);
        let text = Text::at(typing.origin, shown, self.text_font.clone(), self.text_size);
        // 打つ位置の行と、その行の頭から打つ位置までの幅。
        let line = before.matches('\n').count();
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let baseline = text
            .layout()
            .baselines
            .get(line)
            .copied()
            .unwrap_or_default();
        let width = |s: &str| text::advance(s, &self.text_font, self.text_size);
        let start = width(&before[line_start..]);
        let end = if typing.preedit.is_empty() {
            start
        } else {
            width(&format!("{}{}", &before[line_start..], typing.preedit))
        };
        Some(TypingPreview {
            text,
            style: self.text_pen(),
            caret: Point::new(end, baseline),
            preedit: (!typing.preedit.is_empty()).then_some((start, end, baseline)),
        })
    }

    /// 打つ位置 (キャンバス座標)。IME の候補窓をここへ寄せる。
    pub fn typing_caret(&self) -> Option<Point> {
        let preview = self.typing_preview()?;
        Some(preview.text.affine * preview.caret)
    }
}
