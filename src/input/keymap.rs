//! モード別キーマップ表 (仕様書 §5)。
//!
//! キー割り当てはハードコードせず、`(記法, 束縛)` の表から構築する。設定ファイルで
//! 差し替え可能な構造にしておく、という §5 の要求はこの形で満たしている。
//! 設定ファイル (M10、`editor/script.rs`) は [`Keymap::bind`] で割り当てを足す。

use std::collections::{HashMap, HashSet};

use super::command::{
    Action, Display, DrawKind, JumpDirection, MotionKind, Operator, PasteHandle, SimpleAction,
    TransformVerb, ViewAction,
};
use super::key::{Key, KeyParseError};
use crate::mode::Mode;

/// キー列に割り当てられるもの。カウントはパーサ側が管理するので、ここには持たない。
#[derive(Debug, Clone, PartialEq)]
pub enum Bind {
    /// 文法の語。カウントやオペレータと組み合わさる。
    Motion(MotionKind),
    Operator(Operator),
    /// テキストオブジェクト (§4.1 の `ag`)。オペレータの目的語になり、ビジュアルでは
    /// 選択を作る。ノーマルで単独に打っても意味を持たない。
    GroupObject,
    /// テキストオブジェクト (§4.1 の `al`)。`ag` と同じくだが、レイヤーの葉すべてを指す。
    LayerObject,
    Simple(SimpleAction),
    /// 引数まで決まった操作。`:fill #ff0000` のようなものを1つのキーに割り当てる。
    /// オペレータの目的語にはならず、カウントも取らない。既定の表には無く、
    /// 設定ファイル (M10) の `vink.map` はこれを足す。
    Action(Action),
}

/// キー列を引いた結果。
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup {
    /// 割り当てが確定した。
    Bound(Bind),
    /// より長い割り当ての接頭辞。続きの入力を待つ (`g` に対する `gg` など)。
    Prefix,
    /// どの割り当てにも一致しない。
    None,
}

/// 1モード分の表。
#[derive(Debug, Default, Clone)]
pub struct ModeMap {
    binds: HashMap<Vec<Key>, Bind>,
    /// 割り当て済みキー列の真の接頭辞すべて。
    prefixes: HashSet<Vec<Key>>,
}

impl ModeMap {
    /// `(vim風記法, 束縛)` の並びから表を作る。
    pub fn from_pairs(pairs: &[(&str, Bind)]) -> Result<Self, KeymapError> {
        Self::from_tables(&[pairs])
    }

    /// 複数の表を重ねて1つの表を作る。共通の表とモード固有の表を合わせるのに使う。
    ///
    /// 同じキー列が2つの表に現れたらエラーにする。黙って後勝ちにすると、モード固有の
    /// 表が共通の移動を気づかないうちに潰してしまう。
    pub fn from_tables(tables: &[&[(&str, Bind)]]) -> Result<Self, KeymapError> {
        let mut map = Self::default();
        for (notation, bind) in tables.iter().copied().flatten() {
            let keys = Key::parse_seq(notation).map_err(KeymapError::Key)?;
            if map.binds.contains_key(&keys) {
                return Err(KeymapError::Duplicate((*notation).to_owned()));
            }
            map.insert(notation, bind.clone())?;
        }
        Ok(map)
    }

    /// 1つの割り当てを追加する。
    ///
    /// 曖昧さ (あるキー列が、割り当て済みであると同時に別の割り当ての接頭辞でもある状態)
    /// はここで弾く。§5 が要求する「ambiguityが出ない設計」を構築時に強制するため。
    pub fn insert(&mut self, notation: &str, bind: Bind) -> Result<(), KeymapError> {
        let keys = Key::parse_seq(notation).map_err(KeymapError::Key)?;
        if keys.is_empty() {
            return Err(KeymapError::Empty);
        }
        if self.prefixes.contains(keys.as_slice()) {
            return Err(KeymapError::Ambiguous(notation.to_owned()));
        }
        for len in 1..keys.len() {
            if self.binds.contains_key(&keys[..len]) {
                return Err(KeymapError::Ambiguous(notation.to_owned()));
            }
        }
        for len in 1..keys.len() {
            self.prefixes.insert(keys[..len].to_vec());
        }
        self.binds.insert(keys, bind);
        Ok(())
    }

    /// キー列を引く。
    pub fn lookup(&self, keys: &[Key]) -> Lookup {
        if let Some(bind) = self.binds.get(keys) {
            return Lookup::Bound(bind.clone());
        }
        if self.prefixes.contains(keys) {
            return Lookup::Prefix;
        }
        Lookup::None
    }
}

/// 全モード分のキーマップ。
#[derive(Debug, Clone)]
pub struct Keymap {
    modes: HashMap<Mode, ModeMap>,
    /// ノーマルモードでオペレータを打ったあと、目的語を待つあいだの表 (vim の
    /// operator-pending)。ノーマルの `a` (文字の末尾から打つ) と目的語の `ag` を両立させる (§9)。
    operator_pending: ModeMap,
    empty: ModeMap,
}

impl Keymap {
    /// 仕様書 §4.1 のノーマルモード割り当てを組み込んだ既定のキーマップ。
    ///
    /// コマンドラインモードとテキストモードは文字入力そのものを受け取るので、
    /// キーマップ表を持たない。
    pub fn build_default() -> Result<Self, KeymapError> {
        let mut modes = HashMap::new();
        // 移動とビュー操作はどのモードでも同じ意味なので、共通の表を各モードに足す (§4.1)。
        // 変形中だけは hjkl が量の指定になるので足さない。
        modes.insert(
            Mode::Normal,
            ModeMap::from_tables(&[MOVEMENT, NORMAL_MODE])?,
        );
        modes.insert(Mode::Draw, ModeMap::from_tables(&[MOVEMENT, DRAW_MODE])?);
        modes.insert(
            Mode::Visual,
            ModeMap::from_tables(&[MOVEMENT, VISUAL_MODE])?,
        );
        modes.insert(Mode::Transform, ModeMap::from_pairs(TRANSFORM_MODE)?);
        modes.insert(
            Mode::Points,
            ModeMap::from_tables(&[MOVEMENT, POINTS_MODE])?,
        );
        Ok(Self {
            modes,
            operator_pending: ModeMap::from_tables(&[MOVEMENT, OPERATOR_PENDING])?,
            empty: ModeMap::default(),
        })
    }

    /// モードに対応する表。未実装のモードでは空の表を返す。
    pub fn mode(&self, mode: Mode) -> &ModeMap {
        self.modes.get(&mode).unwrap_or(&self.empty)
    }

    /// ノーマルモードでオペレータが目的語を待っているあいだの表。
    pub fn operator_pending(&self) -> &ModeMap {
        &self.operator_pending
    }

    /// 割り当てを1つ足す。設定ファイル (M10) はここを入口にする。
    ///
    /// 既存の割り当てと接頭辞関係になる (曖昧になる) ものは弾く (§5)。
    pub fn bind(&mut self, mode: Mode, notation: &str, bind: Bind) -> Result<(), KeymapError> {
        self.modes.entry(mode).or_default().insert(notation, bind)
    }
}

impl Default for Keymap {
    fn default() -> Self {
        Self::build_default().expect("既定のキーマップが不正")
    }
}

/// どのモードでも同じ意味を持つ移動とビュー操作 (§4.1)。ノーマル・ビジュアル・ドローの
/// 表に足す。
///
/// モーションはどのモードでも「ただ移動する」だけで副作用を持たない。違いはモードの側に
/// あり、ビジュアルでは通った経路が選択に積まれ、ドローでは候補がカーソルに追従する。
/// ヒント (`f`) もジャンプリストもビュー操作もカーソルか表示を動かすだけなので、ここに置く。
///
/// ドローモードの大文字は図形の種類 (`P` `R` `E`) に使うので、ここに大文字を足すときは
/// 衝突しないか確かめる (§9)。衝突すれば構築時に [`KeymapError::Duplicate`] になる。
const MOVEMENT: &[(&str, Bind)] = &[
    // モーション
    ("h", Bind::Motion(MotionKind::Left)),
    ("j", Bind::Motion(MotionKind::Down)),
    ("k", Bind::Motion(MotionKind::Up)),
    ("l", Bind::Motion(MotionKind::Right)),
    ("w", Bind::Motion(MotionKind::NextObject)),
    ("b", Bind::Motion(MotionKind::PrevObject)),
    ("e", Bind::Motion(MotionKind::EndOfObject)),
    ("gg", Bind::Motion(MotionKind::ColumnStart)),
    ("G", Bind::Motion(MotionKind::ColumnEnd)),
    ("0", Bind::Motion(MotionKind::LineStart)),
    ("$", Bind::Motion(MotionKind::LineEnd)),
    ("|", Bind::Motion(MotionKind::ToColumn)),
    // 画面に対する移動。キャンバスではなく見えている範囲で決まる (§4.1)。
    ("H", Bind::Motion(MotionKind::ScreenTop)),
    ("M", Bind::Motion(MotionKind::ScreenMiddleRow)),
    ("L", Bind::Motion(MotionKind::ScreenBottom)),
    ("g0", Bind::Motion(MotionKind::ScreenLeft)),
    ("gm", Bind::Motion(MotionKind::ScreenMiddleColumn)),
    ("g$", Bind::Motion(MotionKind::ScreenRight)),
    // オブジェクトへのヒントジャンプ (§4.1)。ビジュアルでは選択への個別追加になり、
    // オペレータ待ちのあいだは選んだ1つを目的語にする。
    ("f", Bind::Simple(SimpleAction::Hint)),
    // カーソル直下のオブジェクトの注目点へのヒントジャンプ (§4.1)。ドローモードで
    // 既存の図形の角や端点へ繋ぐのに使う。
    ("F", Bind::Simple(SimpleAction::PointHint)),
    // ジャンプリスト (§4.1)。
    (
        "<C-o>",
        Bind::Simple(SimpleAction::Jump(JumpDirection::Back)),
    ),
    (
        "<C-i>",
        Bind::Simple(SimpleAction::Jump(JumpDirection::Forward)),
    ),
    // ビュー操作と表示の切り替え。どちらも `z` 接頭辞 (§4.1)。
    ("zz", Bind::Simple(SimpleAction::View(ViewAction::Center))),
    ("zi", Bind::Simple(SimpleAction::View(ViewAction::ZoomIn))),
    ("zo", Bind::Simple(SimpleAction::View(ViewAction::ZoomOut))),
    ("zr", Bind::Simple(SimpleAction::Toggle(Display::Ruler))),
    ("zg", Bind::Simple(SimpleAction::Toggle(Display::Grid))),
];

/// ノーマルモードの割り当て (§4.1)。
///
/// 目的語 (`ag` `al`) はここではなく [`OPERATOR_PENDING`] に置く。
const NORMAL_MODE: &[(&str, Bind)] = &[
    // オペレータ
    ("d", Bind::Operator(Operator::Delete)),
    ("y", Bind::Operator(Operator::Yank)),
    // 重なり順。vim のインデント (`>>` `<<`) からの類推で、カウントは段数 (§4.1)。
    (">", Bind::Operator(Operator::BringForward)),
    ("<lt>", Bind::Operator(Operator::SendBackward)),
    // 対象を消して描き直す。文字ならテキストモード、図形ならドローモードに入る (§4.1)。
    ("c", Bind::Operator(Operator::Change)),
    // 変形動詞。目的語を取らず、押した瞬間に暗黙の対象を掴む (§4.1)。
    (
        "m",
        Bind::Simple(SimpleAction::Transform(TransformVerb::Move)),
    ),
    (
        "s",
        Bind::Simple(SimpleAction::Transform(TransformVerb::Scale)),
    ),
    (
        "r",
        Bind::Simple(SimpleAction::Transform(TransformVerb::Rotate)),
    ),
    (
        "S",
        Bind::Simple(SimpleAction::Transform(TransformVerb::ScaleAtCenter)),
    ),
    (
        "R",
        Bind::Simple(SimpleAction::Transform(TransformVerb::RotateAtCenter)),
    ),
    // 単発動作
    (
        "p",
        Bind::Simple(SimpleAction::Paste(PasteHandle::YankOrigin)),
    ),
    ("P", Bind::Simple(SimpleAction::Paste(PasteHandle::Anchor))),
    ("x", Bind::Simple(SimpleAction::DeleteUnderCursor)),
    ("u", Bind::Simple(SimpleAction::Undo)),
    ("<C-r>", Bind::Simple(SimpleAction::Redo)),
    (".", Bind::Simple(SimpleAction::Repeat)),
    ("q", Bind::Simple(SimpleAction::MacroRecord)),
    ("@", Bind::Simple(SimpleAction::MacroPlay)),
    // モード遷移
    ("i", Bind::Simple(SimpleAction::EnterMode(Mode::Draw))),
    ("t", Bind::Simple(SimpleAction::EnterMode(Mode::Text))),
    // カーソル直下の文字の末尾から打ち足す (§4.1)。
    ("a", Bind::Simple(SimpleAction::Append)),
    ("o", Bind::Simple(SimpleAction::OpenLayer)),
    (":", Bind::Simple(SimpleAction::EnterMode(Mode::Command))),
    ("v", Bind::Simple(SimpleAction::VisualTouch)),
    ("<C-v>", Bind::Simple(SimpleAction::VisualBlock)),
    ("gv", Bind::Simple(SimpleAction::RestoreSelection)),
    ("B", Bind::Simple(SimpleAction::EditPoints)),
    ("~", Bind::Simple(SimpleAction::ToggleSegment)),
    // 名前つき選択の枠を扱う (§4.1)。`"<reg>v` で覚えた選択を復元する。
    ("\"", Bind::Simple(SimpleAction::NamedSelection)),
];

/// ノーマルモードでオペレータが目的語を待っているあいだの割り当て (vim の operator-pending)。
///
/// モーションは共通の表 ([`MOVEMENT`]) から来る。オペレータを重ねた形 (`dd` `cc`) のために
/// オペレータも並べる。共通の表の `f` は、オペレータ待ちのあいだだけ目的語になる (§4.1)。
/// グループを指す目的語 `ag` とレイヤーを指す `al` はここにだけあり、
/// ノーマルの `a` (文字に打ち足す) とぶつからない。
const OPERATOR_PENDING: &[(&str, Bind)] = &[
    ("d", Bind::Operator(Operator::Delete)),
    ("y", Bind::Operator(Operator::Yank)),
    (">", Bind::Operator(Operator::BringForward)),
    ("<lt>", Bind::Operator(Operator::SendBackward)),
    ("c", Bind::Operator(Operator::Change)),
    // グループ全体を指す目的語 (§4.1)。`dag` `yag` `>ag`。
    ("ag", Bind::GroupObject),
    // レイヤーの葉すべてを指す目的語 (§4.1)。`dal` `yal` `>al` `cal`。
    ("al", Bind::LayerObject),
];

/// 変形中の割り当て (§4.1)。量の指定と確定だけ。
///
/// hjkl はカーソル移動ではなく量の指定になる (`m` は1グリッド、`s` は1%、`r` は1度)。
/// ここに無い打鍵は、確定の仕方を案内するエラーになる。undo や削除を通すと、
/// 掴んだ時点のスナップショットが古くなるため (§9)。
const TRANSFORM_MODE: &[(&str, Bind)] = &[
    ("h", Bind::Motion(MotionKind::Left)),
    ("j", Bind::Motion(MotionKind::Down)),
    ("k", Bind::Motion(MotionKind::Up)),
    ("l", Bind::Motion(MotionKind::Right)),
    ("+", Bind::Simple(SimpleAction::ScaleUniform { grow: true })),
    (
        "-",
        Bind::Simple(SimpleAction::ScaleUniform { grow: false }),
    ),
    // 確定。取り消しは確定してから `u` (§9)。
    ("<CR>", Bind::Simple(SimpleAction::ConfirmTransform)),
    ("<Esc>", Bind::Simple(SimpleAction::ConfirmTransform)),
];

/// ビジュアルモードの割り当て (§4.3)。
///
/// モーションは共通の表 ([`MOVEMENT`]) から来る。違うのは、通った経路が掠めた
/// オブジェクトが選択に積まれること (`v`) と、オペレータが目的語を取らずに即実行される
/// ことだけ。オペレータの即実行はパーサが引き受ける。
const VISUAL_MODE: &[(&str, Bind)] = &[
    ("d", Bind::Operator(Operator::Delete)),
    ("y", Bind::Operator(Operator::Yank)),
    (">", Bind::Operator(Operator::BringForward)),
    ("<lt>", Bind::Operator(Operator::SendBackward)),
    ("c", Bind::Operator(Operator::Change)),
    // 直前の編集を選択集合へ繰り返す (§4.3)。
    (".", Bind::Simple(SimpleAction::Repeat)),
    // グループを選ぶ。重ねると外側へ広げる (§4.3)。
    ("ag", Bind::GroupObject),
    // レイヤーの葉すべてを選ぶ。選んでいても置き換える (§4.3)。
    ("al", Bind::LayerObject),
    // 今の選択集合を名前つきの枠へ覚える (§4.3)。
    ("\"", Bind::Simple(SimpleAction::NamedSelection)),
    (
        "m",
        Bind::Simple(SimpleAction::Transform(TransformVerb::Move)),
    ),
    (
        "s",
        Bind::Simple(SimpleAction::Transform(TransformVerb::Scale)),
    ),
    (
        "r",
        Bind::Simple(SimpleAction::Transform(TransformVerb::Rotate)),
    ),
    (
        "S",
        Bind::Simple(SimpleAction::Transform(TransformVerb::ScaleAtCenter)),
    ),
    (
        "R",
        Bind::Simple(SimpleAction::Transform(TransformVerb::RotateAtCenter)),
    ),
    // 選択を持ったままコマンドラインへ。`:fill` などが選択集合を対象にする (§4.3)。
    (":", Bind::Simple(SimpleAction::EnterMode(Mode::Command))),
    ("<Esc>", Bind::Simple(SimpleAction::CancelVisual)),
];

/// ドローモードの割り当て (§4.2、頂点方式)。
///
/// モーションは共通の表 ([`MOVEMENT`]) から来て、意味もノーマルと同じ「ただの移動」。
/// 線を確定するのは `Space` (頂点を打つ) だけで、移動と編集が分離している。
/// 縦横の移動を合成してから打てば斜め線になる。`w` `b` `f` で既存の図形へ飛んでから
/// 打てば、その点に繋がる。
///
/// `P` `B` `R` `E` は次に確定するものの種類を変えるだけで、点は置かない。ドローモードで
/// 独自に割り当てる大文字は図形の種類に使う (§9)。
const DRAW_MODE: &[(&str, Bind)] = &[
    ("<Space>", Bind::Simple(SimpleAction::PlaceVertex)),
    ("<BS>", Bind::Simple(SimpleAction::UndoVertex)),
    ("<CR>", Bind::Simple(SimpleAction::FinishAndContinue)),
    ("<Esc>", Bind::Simple(SimpleAction::FinishPath)),
    ("P", Bind::Simple(SimpleAction::SetDrawKind(DrawKind::Path))),
    (
        "B",
        Bind::Simple(SimpleAction::SetDrawKind(DrawKind::Curve)),
    ),
    ("R", Bind::Simple(SimpleAction::SetDrawKind(DrawKind::Rect))),
    (
        "E",
        Bind::Simple(SimpleAction::SetDrawKind(DrawKind::Ellipse)),
    ),
];

/// 制御点の編集 (§4.7)。掴んだ点はカーソルに付いて動くので、移動は共通の表 ([`MOVEMENT`])
/// のまま。`f` は編集しているパスの点にラベルを振り直す (エディタの側で読み替える)。
const POINTS_MODE: &[(&str, Bind)] = &[
    ("c", Bind::Simple(SimpleAction::ToggleCorner)),
    ("<Esc>", Bind::Simple(SimpleAction::FinishPointEdit)),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeymapError {
    Key(KeyParseError),
    /// 空のキー列。
    Empty,
    /// 他の割り当てと接頭辞関係にある。
    Ambiguous(String),
    /// 同じキー列が重ねた表の両方にある。
    Duplicate(String),
}

impl std::fmt::Display for KeymapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Key(e) => write!(f, "キー記法が不正: {e}"),
            Self::Empty => f.write_str("キー列が空"),
            Self::Ambiguous(s) => write!(f, "他の割り当てと接頭辞関係にあり曖昧: {s}"),
            Self::Duplicate(s) => write!(f, "同じキー列が2つの表にある: {s}"),
        }
    }
}

impl std::error::Error for KeymapError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(s: &str) -> Vec<Key> {
        Key::parse_seq(s).unwrap()
    }

    #[test]
    fn 既定のキーマップが構築できる() {
        let keymap = Keymap::build_default().expect("構築に失敗");
        assert_eq!(
            keymap.mode(Mode::Normal).lookup(&keys("j")),
            Lookup::Bound(Bind::Motion(MotionKind::Down))
        );
    }

    #[test]
    fn 表を持たないモードは空の表を返す() {
        // コマンドラインモードは文字入力をそのまま受けるのでキーマップを持たない。
        let keymap = Keymap::default();
        assert_eq!(keymap.mode(Mode::Command).lookup(&keys("j")), Lookup::None);
    }

    #[test]
    fn ドローモードの表はノーマルモードと独立している() {
        let keymap = Keymap::default();
        assert_eq!(
            keymap.mode(Mode::Draw).lookup(&keys("j")),
            Lookup::Bound(Bind::Motion(MotionKind::Down))
        );
        assert_eq!(
            keymap.mode(Mode::Draw).lookup(&keys("<Space>")),
            Lookup::Bound(Bind::Simple(SimpleAction::PlaceVertex))
        );
        assert_eq!(
            keymap.mode(Mode::Draw).lookup(&keys("<CR>")),
            Lookup::Bound(Bind::Simple(SimpleAction::FinishAndContinue))
        );
        // ノーマルモード専用の編集は引けない
        for other in ["d", "x", "u", "p", "m", "."] {
            assert_eq!(
                keymap.mode(Mode::Draw).lookup(&keys(other)),
                Lookup::None,
                "{other}"
            );
        }
        // 大文字は図形の種類 (§9)。ノーマルの `P` (ペースト) や `R` (回転) とは別物
        assert_eq!(
            keymap.mode(Mode::Draw).lookup(&keys("R")),
            Lookup::Bound(Bind::Simple(SimpleAction::SetDrawKind(DrawKind::Rect)))
        );
    }

    #[test]
    fn 移動とビュー操作はノーマルとビジュアルとドローで共通() {
        // モーションはどのモードでも「ただ移動する」(§4.1)。作図中にズームや跳躍が
        // 黙って無視されないよう、同じ表を各モードに足している。
        let keymap = Keymap::default();
        for (notation, _) in MOVEMENT {
            let expected = keymap.mode(Mode::Normal).lookup(&keys(notation));
            assert!(matches!(expected, Lookup::Bound(_)), "{notation}");
            for mode in [Mode::Visual, Mode::Draw] {
                assert_eq!(
                    keymap.mode(mode).lookup(&keys(notation)),
                    expected,
                    "{mode:?} {notation}"
                );
            }
        }
        // 変形中は hjkl が量の指定なので、共通の表は足さない
        assert_eq!(
            keymap.mode(Mode::Transform).lookup(&keys("zi")),
            Lookup::None
        );
    }

    #[test]
    fn 重ねた表に同じキー列があれば拒否する() {
        // モード固有の表が共通の移動を黙って潰さないように。
        let common: &[(&str, Bind)] = &[("G", Bind::Motion(MotionKind::ColumnEnd))];
        let mode: &[(&str, Bind)] = &[("G", Bind::Simple(SimpleAction::Repeat))];
        assert!(matches!(
            ModeMap::from_tables(&[common, mode]),
            Err(KeymapError::Duplicate(_))
        ));
    }

    #[test]
    fn 変形中の表は量の指定と確定だけを持つ() {
        let keymap = Keymap::default();
        let transform = keymap.mode(Mode::Transform);
        assert_eq!(
            transform.lookup(&keys("l")),
            Lookup::Bound(Bind::Motion(MotionKind::Right))
        );
        assert_eq!(
            transform.lookup(&keys("<Esc>")),
            Lookup::Bound(Bind::Simple(SimpleAction::ConfirmTransform))
        );
        for other in ["u", "x", "d", "w", "r", ":"] {
            assert_eq!(transform.lookup(&keys(other)), Lookup::None, "{other}");
        }
        // ノーマルモードには変形中の割り当てが無い
        assert_eq!(keymap.mode(Mode::Normal).lookup(&keys("+")), Lookup::None);
    }

    #[test]
    fn 複数キーの割り当ては接頭辞を報告する() {
        let map = Keymap::default();
        let normal = map.mode(Mode::Normal);
        assert_eq!(normal.lookup(&keys("g")), Lookup::Prefix);
        assert_eq!(
            normal.lookup(&keys("gg")),
            Lookup::Bound(Bind::Motion(MotionKind::ColumnStart))
        );
    }

    #[test]
    fn 未割り当てのキーはnoneになる() {
        let map = Keymap::default();
        assert_eq!(map.mode(Mode::Normal).lookup(&keys("Z")), Lookup::None);
    }

    #[test]
    fn 接頭辞関係になる割り当ては拒否される() {
        // 先に短い方を入れてから長い方
        let mut map = ModeMap::default();
        map.insert("d", Bind::Operator(Operator::Delete)).unwrap();
        assert!(matches!(
            map.insert("dd", Bind::Simple(SimpleAction::Repeat)),
            Err(KeymapError::Ambiguous(_))
        ));

        // 先に長い方を入れてから短い方
        let mut map = ModeMap::default();
        map.insert("gg", Bind::Motion(MotionKind::ColumnStart))
            .unwrap();
        assert!(matches!(
            map.insert("g", Bind::Operator(Operator::Delete)),
            Err(KeymapError::Ambiguous(_))
        ));
    }

    #[test]
    fn 修飾キー付きの割り当てを引ける() {
        let map = Keymap::default();
        assert_eq!(
            map.mode(Mode::Normal).lookup(&keys("<C-r>")),
            Lookup::Bound(Bind::Simple(SimpleAction::Redo))
        );
    }

    #[test]
    fn alはオペレータ待ちとビジュアルに割り当てている() {
        let map = Keymap::default();
        assert_eq!(
            map.operator_pending().lookup(&keys("al")),
            Lookup::Bound(Bind::LayerObject)
        );
        assert_eq!(
            map.mode(Mode::Visual).lookup(&keys("al")),
            Lookup::Bound(Bind::LayerObject)
        );
        // ノーマルで単独に打った `a` は打ち足す動詞なので、`al` は目的語として引けない。
        assert_eq!(
            map.mode(Mode::Normal).lookup(&keys("a")),
            Lookup::Bound(Bind::Simple(SimpleAction::Append))
        );
        assert_eq!(map.mode(Mode::Normal).lookup(&keys("al")), Lookup::None);
        // ドローモードには無い。
        assert_eq!(map.mode(Mode::Draw).lookup(&keys("al")), Lookup::None);
    }

    #[test]
    fn ダブルクォートはノーマルとビジュアルに割り当てている() {
        let map = Keymap::default();
        for mode in [Mode::Normal, Mode::Visual] {
            assert_eq!(
                map.mode(mode).lookup(&keys("\"")),
                Lookup::Bound(Bind::Simple(SimpleAction::NamedSelection)),
                "{mode:?}"
            );
        }
        assert_eq!(map.mode(Mode::Draw).lookup(&keys("\"")), Lookup::None);
    }
}
