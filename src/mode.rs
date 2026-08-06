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
    /// ファイルI/O・設定・数値指定変形。
    Command,
}

impl Mode {
    /// ステータスラインに出す表示名 (§6)。
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Draw => "DRAW",
            Self::Visual => "VISUAL",
            Self::Command => "COMMAND",
        }
    }
}
