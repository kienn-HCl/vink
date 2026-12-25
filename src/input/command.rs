//! 操作の語彙 — モーション・オペレータ・単発の動作と、それらをまとめた [`Action`]
//! (仕様書 §4.1, §5)。
//!
//! 「オペレータ + モーション」という文法 (§1) をそのまま型にしている。
//! 語を増やすときは、ここに variant を足して
//! [`crate::input::keymap`] の表に1行加えるだけで済むようにしてある。

use kurbo::Vec2;

use crate::mode::Mode;

/// カウントを適用する前のモーション種別。キーマップ表が保持するのはこちら。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MotionKind {
    /// `h` — 左へ1グリッド。
    Left,
    /// `j` — 下へ1グリッド。
    Down,
    /// `k` — 上へ1グリッド。
    Up,
    /// `l` — 右へ1グリッド。
    Right,
    /// `w` — 次のオブジェクトへ。
    NextObject,
    /// `b` — 前のオブジェクトへ。
    PrevObject,
    /// `e` — いまのオブジェクトの末尾へ。すでに末尾にいれば次のオブジェクトの末尾へ。
    EndOfObject,
    /// `gg` — 現在列(現在のx座標)の上端。カウント付きの `{N}gg` はグリッドの N 行目。
    ColumnStart,
    /// `G` — 現在列(現在のx座標)の下端。カウント付きの `{N}G` はグリッドの N 行目。
    ColumnEnd,
    /// `0` — 現在行(現在のy座標)の左端。
    LineStart,
    /// `$` — 現在行(現在のy座標)の右端。
    LineEnd,
    /// `|` — グリッドの N 列目 (vim の桁移動)。カウント無しは 0 列目 (左端)。
    ToColumn,
    /// `H` — 表示領域の上端。
    ScreenTop,
    /// `M` — 表示領域の中央の行。
    ScreenMiddleRow,
    /// `L` — 表示領域の下端。
    ScreenBottom,
    /// `g0` — 表示領域の左端。
    ScreenLeft,
    /// `gm` — 表示領域の中央の列。
    ScreenMiddleColumn,
    /// `g$` — 表示領域の右端。
    ScreenRight,
}

impl MotionKind {
    /// カウントを意味として使うか (§4.1)。使わないものに 2 以上を付けるとパーサが
    /// エラーにする。語を足したときにここで気づけるよう網羅して書く。
    pub fn uses_count(self) -> bool {
        match self {
            Self::Left
            | Self::Down
            | Self::Up
            | Self::Right
            | Self::NextObject
            | Self::PrevObject
            | Self::EndOfObject
            | Self::ColumnStart
            | Self::ColumnEnd
            | Self::ToColumn => true,
            Self::LineStart
            | Self::LineEnd
            | Self::ScreenTop
            | Self::ScreenMiddleRow
            | Self::ScreenBottom
            | Self::ScreenLeft
            | Self::ScreenMiddleColumn
            | Self::ScreenRight => false,
        }
    }

    /// カウントを適用して確定したモーションにする。`count` は打たれたカウントで、
    /// 打たれていなければ `None`。
    ///
    /// 相対的に動くもの (hjkl と `w` `b` `e`) はカウントを倍数に取り、無ければ 1。
    /// `gg` `G` はカウントがあれば N 行目へ、無ければ端へ飛ぶ (vim の `{N}G` と
    /// `G` の関係)。`|` はカウントを列番号に取る。それ以外の端へ飛ぶもの (`0` `$`
    /// `H` `M` `L` `g0` `gm` `g$`) はカウントを取らない (2 以上はパーサが拒否する / §4.1)。
    pub fn with_count(self, count: Option<u32>) -> Motion {
        let times = count.unwrap_or(1);
        match self {
            Self::Left => Motion::Left(times),
            Self::Down => Motion::Down(times),
            Self::Up => Motion::Up(times),
            Self::Right => Motion::Right(times),
            Self::NextObject => Motion::NextObject(times),
            Self::PrevObject => Motion::PrevObject(times),
            Self::EndOfObject => Motion::EndOfObject(times),
            Self::ColumnStart => count.map_or(Motion::ColumnStart, Motion::Row),
            Self::ColumnEnd => count.map_or(Motion::ColumnEnd, Motion::Row),
            Self::ToColumn => Motion::Column(count.unwrap_or(0)),
            Self::LineStart => Motion::LineStart,
            Self::LineEnd => Motion::LineEnd,
            Self::ScreenTop => Motion::ScreenTop,
            Self::ScreenMiddleRow => Motion::ScreenMiddleRow,
            Self::ScreenBottom => Motion::ScreenBottom,
            Self::ScreenLeft => Motion::ScreenLeft,
            Self::ScreenMiddleColumn => Motion::ScreenMiddleColumn,
            Self::ScreenRight => Motion::ScreenRight,
        }
    }
}

/// カウントを適用済みのモーション。`10j` は `Motion::Down(10)` になる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left(u32),
    Down(u32),
    Up(u32),
    Right(u32),
    NextObject(u32),
    PrevObject(u32),
    EndOfObject(u32),
    ColumnStart,
    ColumnEnd,
    LineStart,
    LineEnd,
    /// `{N}gg` / `{N}G` — x を保ったまま、グリッドの N 行目 (y = N × グリッド幅) へ。
    /// 0 始まりで、`{N}G` は `gg{N}j` と同じ所に着く (§9)。
    Row(u32),
    /// `{N}|` — y を保ったまま、グリッドの N 列目 (x = N × グリッド幅) へ。0 始まり。
    Column(u32),
    ScreenTop,
    ScreenMiddleRow,
    ScreenBottom,
    ScreenLeft,
    ScreenMiddleColumn,
    ScreenRight,
}

impl Motion {
    /// ジャンプリストに積む移動か (§4.1 の `<C-o>` / `<C-i>`)。
    ///
    /// vim と同じく、hjkl のような1歩ずつの移動は積まない。積むと1つ戻るのに
    /// 何度も打つことになり、履歴として役に立たなくなる。
    pub fn is_jump(self) -> bool {
        !matches!(
            self,
            Self::Left(_) | Self::Right(_) | Self::Up(_) | Self::Down(_)
        )
    }
}

/// 目的語としてモーション or 選択集合を取る操作 (§4.1)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operator {
    /// `d` — 削除。
    Delete,
    /// `y` — ヤンク。
    Yank,
    /// `>` — 重なり順で前面へ。カウントで段数 (`3>>` で3つ前へ)。
    BringForward,
    /// `<` — 重なり順で背面へ。
    SendBackward,
    /// `c` — 1つの対象を消して描き直す (§4.1)。文字は中身を空にしてテキストモードで、
    /// 図形は消してその始点からドローモードで描き直す。
    Change,
}

impl Operator {
    /// 目的語を省いた形 (およびビジュアル) でカウントを意味として使うか (§4.1)。
    /// `>` `<` は段数に使い、`d` `y` `c` は使わない。モーションを目的語に取るときは
    /// モーションの側が決める。
    pub fn uses_count(self) -> bool {
        match self {
            Self::BringForward | Self::SendBackward => true,
            Self::Delete | Self::Yank | Self::Change => false,
        }
    }

    /// 打鍵の記法 (showcmd の表示に使う)。`<` はキー記法では `<lt>` だが、
    /// ステータスラインには記号そのままを出す。
    pub fn notation(self) -> &'static str {
        match self {
            Self::Delete => "d",
            Self::Yank => "y",
            Self::BringForward => ">",
            Self::SendBackward => "<",
            Self::Change => "c",
        }
    }
}

/// 押した瞬間に暗黙の対象を掴んで変形を始める動詞 (§4.1)。
///
/// オペレータと違って目的語を取らない。目的語の句と量の句がどちらも hjkl と
/// カウントを使うため、両方を1つのキー列に並べると `s10l` が「掃引で対象を選ぶ」のか
/// 「+10%」なのか見分けられなくなる。vim でも `s` `r` `m` はオペレータではない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransformVerb {
    /// `m` — 移動。
    Move,
    /// `s` — スケール。基準点はカーソル。
    Scale,
    /// `r` — 回転。基準点はカーソル。
    Rotate,
    /// `S` — スケール。基準点は対象自身の中心。
    ScaleAtCenter,
    /// `R` — 回転。基準点は対象自身の中心。
    RotateAtCenter,
}

impl TransformVerb {
    /// 変形の基準点を対象自身の中心に取るか。小文字はカーソル、大文字は対象中心。
    pub fn pivots_at_center(self) -> bool {
        matches!(self, Self::ScaleAtCenter | Self::RotateAtCenter)
    }
}

/// 目的語を取らない単発の動作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimpleAction {
    /// `~` — カーソル直下の区間の直線と曲線を切り替える (§4.1)。
    ToggleSegment,
    /// `B` — カーソル直下のパスの頂点と制御点の編集に入る (§4.7)。
    EditPoints,
    /// 制御点の編集中の `c` — 掴んだ制御点だけを動かすか、反対側も揃えるかを切り替える。
    ToggleCorner,
    /// 制御点の編集中の `ESC` — 形を確定してノーマルへ戻る。
    FinishPointEdit,
    /// `u` — undo。
    Undo,
    /// `o` — 新しいレイヤーを作ってそこから描き始める (§4.2)。
    OpenLayer,
    /// `a` — カーソル直下の文字の末尾から打ち足すテキストモードに入る (§4.1)。
    Append,
    /// ビジュアルの `ag` — カーソル直下の葉を含むいちばん内側のグループを選ぶ。既に選んで
    /// いれば1つ外側へ広げる (§4.3)。カウントは段数。
    SelectGroup,
    /// ビジュアルの `al` — カーソル直下の葉が属するレイヤーの葉すべてを選ぶ (§4.3)。
    /// すでに選んでいても置き換える。カウントは付けられない。
    SelectLayer,
    /// `"` — 名前つき選択の枠を扱う (§4.1、§4.3)。次の打鍵が枠名になる。
    NamedSelection,
    /// `<C-r>` — redo。
    Redo,
    /// `x` — カーソル直下のオブジェクトを削除 (`d` の短縮)。
    DeleteUnderCursor,
    /// `p` / `P` — カーソル位置へペースト。
    Paste(PasteHandle),
    /// `.` — 直前の編集コマンドの繰り返し。
    Repeat,
    /// ノーマルモードからのモード遷移。
    EnterMode(Mode),
    /// `v` — 通過したオブジェクトを積み上げる選択を始める (§4.3)。
    VisualTouch,
    /// `<C-v>` — 矩形に完全に含まれるものを選ぶ選択を始める (§4.3)。
    VisualBlock,
    /// ビジュアルモードの `ESC` — 選択を捨ててノーマルへ戻る。
    CancelVisual,
    /// `m` `s` `r` `S` `R` — 暗黙の対象を掴んで変形を始める (§4.1)。
    Transform(TransformVerb),
    /// `f` — オブジェクトへのヒントジャンプを始める (§4.1)。
    Hint,
    /// `F` — カーソル直下のオブジェクトの注目点へのヒントジャンプを始める (§4.1)。
    PointHint,
    /// `gv` — 直前の選択を復元してビジュアルモードへ戻る (§4.3)。
    RestoreSelection,
    /// `zr` `zg` — 表示の切り替え (§4.1)。`:set ruler!` `:set grid!` と同じ。
    Toggle(Display),
    /// `zz` `zi` `zo` — ビューの操作 (§4.1)。
    View(ViewAction),
    /// `<C-o>` `<C-i>` — ジャンプリストを遡る / 戻る (§4.1)。
    Jump(JumpDirection),
    /// `q` — マクロの録画を開始する (次のキーがレジスタ名) / 録画中なら終了する。
    MacroRecord,
    /// `@` — マクロを再生する (次のキーがレジスタ名)。
    MacroPlay,
    /// 変形中の `+` / `-` — 縦横まとめて拡大・縮小する (§4.1)。
    ScaleUniform { grow: bool },
    /// 変形中の `ESC` / `Enter` — 変形を確定する。
    ///
    /// 取り消しは `u` に任せる。量を調整したあとはほぼ必ず残したいので、確定に
    /// 余分な1打鍵を要求しない。ドローモードの `ESC` が「確定してノーマルへ」で
    /// あるのとも揃う (§9)。
    ConfirmTransform,
    /// ドローモードの `Space` — カーソル位置に頂点を打つ (§4.2)。
    PlaceVertex,
    /// ドローモードの `Backspace` — 直前の頂点を取り消す (§4.2)。
    UndoVertex,
    /// ドローモードの `ESC` — パスを確定してノーマルへ戻る (§4.2)。
    FinishPath,
    /// ドローモードの `Enter` — パスを確定し、その場から新しいパスを始める (§4.2)。
    FinishAndContinue,
    /// ドローモードの `P` `R` `E` — 次に確定するものの種類を変える (§4.2)。
    SetDrawKind(DrawKind),
}

impl SimpleAction {
    /// 前置されたカウントを意味として使うか (§4.1)。語を足したときにコンパイラが
    /// 気づけるよう `_` で受けずに網羅する。
    pub fn uses_count(self) -> bool {
        match self {
            Self::SelectGroup
            | Self::View(ViewAction::ZoomIn | ViewAction::ZoomOut)
            | Self::Jump(_)
            | Self::MacroPlay
            | Self::ScaleUniform { .. } => true,
            Self::ToggleSegment
            | Self::EditPoints
            | Self::ToggleCorner
            | Self::FinishPointEdit
            | Self::Undo
            | Self::OpenLayer
            | Self::Append
            | Self::SelectLayer
            | Self::NamedSelection
            | Self::Redo
            | Self::DeleteUnderCursor
            | Self::Paste(_)
            | Self::Repeat
            | Self::EnterMode(_)
            | Self::VisualTouch
            | Self::VisualBlock
            | Self::CancelVisual
            | Self::Transform(_)
            | Self::Hint
            | Self::PointHint
            | Self::RestoreSelection
            | Self::Toggle(_)
            | Self::View(ViewAction::Center)
            | Self::MacroRecord
            | Self::ConfirmTransform
            | Self::PlaceVertex
            | Self::UndoVertex
            | Self::FinishPath
            | Self::FinishAndContinue
            | Self::SetDrawKind(_) => false,
        }
    }
}

/// 表示の真偽の設定 (§6)。`zr` `zg` と `:set ruler` `:set grid` の両方が指す。
///
/// `z` はビュー操作の接頭辞 (`zz` `zi` `zo`) なので、見え方の切り替えもここに属する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    /// `zr` / `:set ruler` — カーソルからの相対目盛り。
    Ruler,
    /// `zg` / `:set grid` — グリッド線。
    Grid,
    /// `:set focus` — 今のレイヤーのほかを薄く描き、選択とオペレータを今のレイヤーに限る。
    Focus,
    /// `:set backgroundvisible` — トレース用の下敷きを描くか。下敷きそのものは消さない
    /// (`:nobackground` とは別)。
    BackgroundVisible,
}

impl Display {
    /// すべての表示の設定。`:set` が名前を引き、補完が候補を作るのに使う。
    pub const ALL: [Display; 4] = [
        Display::Grid,
        Display::Ruler,
        Display::Focus,
        Display::BackgroundVisible,
    ];

    /// `:set` での名前。
    pub fn name(self) -> &'static str {
        match self {
            Self::Ruler => "ruler",
            Self::Grid => "grid",
            Self::Focus => "focus",
            Self::BackgroundVisible => "backgroundvisible",
        }
    }
}

/// ジャンプリストのどちら向きか (§4.1)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpDirection {
    /// `<C-o>` — 古いほうへ。
    Back,
    /// `<C-i>` — 新しいほうへ。
    Forward,
}

/// `z` 接頭辞で行うビューの操作 (§4.1)。
///
/// カーソルを動かさないので、オペレータの目的語にはならない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewAction {
    /// `zz` — カーソルを表示領域の中央へ持ってくる。
    Center,
    /// `zi` — 拡大。固定点はカーソル。
    ZoomIn,
    /// `zo` — 縮小。固定点はカーソル。
    ZoomOut,
}

/// ドローモードで次に確定するものの種類 (§4.2)。
///
/// 直前に確定した点からカーソルまでの区間に、この種類の候補がうっすら出る。
/// 種類は明示的に変えるまで続く。矩形と楕円は同じ区間を対角とする外接矩形で
/// 決まるので、`R` と `E` で操作が割れない。
///
/// キーは SVG の要素名の頭文字で、Inkscape の道具の割り当てとも一致する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawKind {
    /// `P` — パス。確定した点が線で繋がっていく。
    #[default]
    Path,
    /// `B` — 曲線。確定した点をすべて通るなめらかな曲線になる。`P` と続けて打てば、直線と曲線が
    /// 繋がった1本のパスになる。
    Curve,
    /// `R` — 矩形。
    Rect,
    /// `E` — 楕円。
    Ellipse,
}

impl DrawKind {
    /// 続けて確定すると1本のパスに繋がる種類 (パスと曲線)。
    pub fn is_line(self) -> bool {
        matches!(self, Self::Path | Self::Curve)
    }

    /// ステータスラインに出す名前。
    pub fn label(self) -> &'static str {
        match self {
            Self::Path => "PATH",
            Self::Curve => "CURVE",
            Self::Rect => "RECT",
            Self::Ellipse => "ELLIPSE",
        }
    }
}

/// ペーストするとき、どの点をカーソルに合わせるか (§4.1)。
///
/// どちらの場合も、複数オブジェクトの相対配置はそのまま保たれる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteHandle {
    /// `p` — ヤンクしたときのカーソル。握った位置がそのまま新しいカーソル位置に来る。
    YankOrigin,
    /// `P` — 先頭オブジェクトの代表点。カーソルが貼り先の始点になる。
    Anchor,
}

/// オペレータが取る目的語。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// モーションで指した範囲。
    Motion(Motion),
    /// 暗黙の対象 (§3.2)。ビジュアルからなら選択集合、ノーマルからならカーソル直下。
    /// `dd` `yy` とビジュアルモードのオペレータが取る。
    Implicit,
    /// `ag` — カーソル直下の葉を含むグループ (§4.1)。数は内側から何段目か (1 がいちばん内側)。
    /// `d2ag` は1つ外側のグループを指す。
    Group(u32),
    /// `al` — カーソル直下の葉が属するレイヤーの葉すべて (§4.1)。レイヤーの箱は指さない。
    /// カウントは付けられない。
    Layer,
    /// `f` + ラベル — ヒントで選んだオブジェクト1つ (§4.1)。途中にある図形は巻き込まない。
    /// ラベルはエディタが入力待ちのあいだに出し、選ばれたらその1つだけを対象にする。
    Hint,
}

/// 変形の量 (§4.1)。動詞ごとに使うものだけが意味を持つ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformAmount {
    /// `m` の移動量 (キャンバス座標)。
    pub delta: Vec2,
    /// `s` `S` の倍率。軸ごと。
    pub scale: Vec2,
    /// `r` `R` の回転角 (度)。
    pub angle: f64,
}

impl Default for TransformAmount {
    fn default() -> Self {
        Self {
            delta: Vec2::ZERO,
            scale: Vec2::new(1.0, 1.0),
            angle: 0.0,
        }
    }
}

/// エディタに頼める操作 (§5)。[`crate::editor::Editor::run`] が受ける。
///
/// キー割り当て・`:` コマンド・`.`・マクロの再生は、どれもこの形を通ってエディタに届く。
/// 引数を持てるので、キーに `:fill #ff0000` のような操作も割り当てられる
/// ([`crate::input::keymap::Bind::Action`]。設定ファイルの `vink.map` が使う)。
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// モーション。カーソルを動かす。変形中は量の指定になる (§4.1)。
    Move(Motion),
    /// オペレータ + 目的語。
    ///
    /// `count` は目的語が使わなかったカウント。モーションを目的語に取ったときは
    /// モーションが消費するので 1 になる (`2d3w` は `NextObject(6)`)。目的語を省いた形
    /// (`3>>`、ビジュアルの `3>`) ではここに入り、`>` `<` が段数として使う。`d` `y` `c` は
    /// カウントを使わないので、ここに来るのは 1 のときだけ (2 以上はパーサが拒否する / §4.1)。
    Operate {
        operator: Operator,
        target: Target,
        count: u32,
    },
    /// 引数を取らない単発の動作。`count` は前置されたカウント (無指定なら 1)。
    /// `25+` の 25 や `3zi` の 3 がここに入る。
    Simple { action: SimpleAction, count: u32 },
    /// 暗黙の対象 (§3.2) を量どおりに変形して、その場で確定する。
    /// `.` による変形の繰り返しと `:move` `:scale` `:rotate` がこれになる。
    TransformBy {
        verb: TransformVerb,
        amount: TransformAmount,
    },
    /// `:` コマンドを1行実行する。先頭の `:` は含めない (`"fill #ff0000"`)。
    Ex(String),
    /// マクロの再生 (§4.1 の `@<reg>`)。`count` 回繰り返す。
    PlayMacro { register: char, count: u32 },
}
