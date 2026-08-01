//! モード定義 (仕様書 §4)。

/// 編集モード。文法の解釈を切り替えるスイッチであり、ツールごとには増やさない (§1)。
///
/// §4 の表をそのまま型にしている。M1 で実際に入るのは `Normal` だけだが、
/// キーマップがモード別テーブルである以上、モードの語彙は先に揃っている必要がある。
#[allow(dead_code, reason = "Normal 以外へ遷移するのは M2 以降")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// 移動・オペレータ・モード遷移のハブ。
    Normal,
    /// 点を打つ・線/図形を描く (M2)。
    Draw,
    /// 選択の構築 (M4)。
    Visual,
    /// ファイルI/O・設定・数値指定変形 (M4)。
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
