//! モード定義 (仕様書 §4)。

/// 編集モード。文法の解釈を切り替えるスイッチであり、ツールごとには増やさない (§1)。
///
/// §4 の表をそのまま型にしている。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// 移動・オペレータ・モード遷移のハブ。
    Normal,
    /// 点を打つ・線/図形を描く。
    Draw,
    /// 選択の構築。
    Visual,
    /// 変形動詞 (`m` `s` `r` `S` `R`) を押してから確定するまで (§4.1)。
    ///
    /// ツールとしてのモードではなく、動詞が量を待っている途中の状態。vim の
    /// operator-pending と同じ位置づけで、量の指定と確定だけを受ける専用の表を持つ。
    Transform,
    /// ファイルI/O・設定・数値指定変形。
    Command,
    /// キャンバスの上で文字を打つ (M13)。コマンドラインと同じく表を持たず、打鍵を字として受ける。
    Text,
    /// パスの頂点と制御点を動かす (M14)。掴んだ点がカーソルに付いて動く。
    Points,
}

impl Mode {
    /// ステータスラインに出す表示名 (§6)。
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Draw => "DRAW",
            Self::Visual => "VISUAL",
            Self::Transform => "TRANSFORM",
            Self::Command => "COMMAND",
            Self::Text => "TEXT",
            Self::Points => "POINTS",
        }
    }
}
