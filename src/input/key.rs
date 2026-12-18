//! キーの内部表現と、vim風記法 (`gg`, `<C-v>`, `<Esc>`) との相互変換。
//!
//! winit に依存しない表現にしてあるので、パーサとキーマップは単体テストできる。
//! 記法をそのままキーマップ定義に使えるようにしてあり、将来 TOML 設定ファイル
//! (§8) を読む場合もこの `parse_seq` がそのまま入口になる。

use std::fmt;

/// 修飾キー込みの1打鍵。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub code: KeyCode,
    pub ctrl: bool,
}

/// 修飾を除いたキー本体。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyCode {
    /// 文字キー。Shift は適用済み (`G` と `g` は別のキー)。
    Char(char),
    Esc,
    Enter,
    Backspace,
    Tab,
    /// Shift-Tab。`Key` が Shift を持たないので、別のキーとして扱う。
    /// 文字キーの Shift は `Char` に畳み込まれている (`G` と `g` が別) ため、
    /// 名前つきキーにだけこの扱いが要る。
    BackTab,
    Up,
    Down,
    /// 文字を打つモードで、打つ位置を動かす (M13)。
    Left,
    Right,
}

impl Key {
    pub fn char(c: char) -> Self {
        Self {
            code: KeyCode::Char(c),
            ctrl: false,
        }
    }

    pub fn ctrl(c: char) -> Self {
        Self {
            code: KeyCode::Char(c),
            ctrl: true,
        }
    }

    pub fn special(code: KeyCode) -> Self {
        Self { code, ctrl: false }
    }

    /// 数字キーなら 0-9 の値を返す。カウント前置の解釈に使う。
    pub fn digit(self) -> Option<u32> {
        match self.code {
            KeyCode::Char(c) if !self.ctrl => c.to_digit(10),
            _ => None,
        }
    }

    /// マクロのレジスタ名として使える打鍵なら、その文字を返す (§4.1)。
    pub fn register_name(self) -> Option<char> {
        match self.code {
            KeyCode::Char(c) if !self.ctrl && c.is_ascii_alphanumeric() => Some(c),
            _ => None,
        }
    }

    /// ヒントのラベル文字として使える打鍵なら、その文字を返す (§4.1)。
    pub fn label_char(self) -> Option<char> {
        match self.code {
            KeyCode::Char(c) if !self.ctrl && c.is_ascii_lowercase() => Some(c),
            _ => None,
        }
    }

    /// vim風記法の1キー列を解釈する。
    ///
    /// - 通常の文字はそのまま1キー: `"hjkl"` → 4キー
    /// - `<...>` は特殊キー: `<Esc>` `<CR>` `<BS>` `<Tab>` `<Space>` `<lt>`
    /// - `<C-x>` は Ctrl 修飾
    pub fn parse_seq(s: &str) -> Result<Vec<Self>, KeyParseError> {
        let mut keys = Vec::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '<' {
                keys.push(Self::char(c));
                continue;
            }
            let mut name = String::new();
            loop {
                match chars.next() {
                    Some('>') => break,
                    Some(c) => name.push(c),
                    None => return Err(KeyParseError::UnterminatedAngle(s.to_owned())),
                }
            }
            keys.push(Self::parse_named(&name).ok_or(KeyParseError::UnknownKey(name))?);
        }
        Ok(keys)
    }

    fn parse_named(name: &str) -> Option<Self> {
        if let Some(rest) = name.strip_prefix("C-") {
            let mut it = rest.chars();
            let c = it.next()?;
            if it.next().is_some() {
                return None;
            }
            return Some(Self::ctrl(c));
        }
        let code = match name {
            "Esc" => KeyCode::Esc,
            "CR" | "Enter" => KeyCode::Enter,
            "BS" => KeyCode::Backspace,
            "Tab" => KeyCode::Tab,
            "S-Tab" => KeyCode::BackTab,
            "Up" => KeyCode::Up,
            "Down" => KeyCode::Down,
            "Left" => KeyCode::Left,
            "Right" => KeyCode::Right,
            "Space" => KeyCode::Char(' '),
            "lt" => KeyCode::Char('<'),
            _ => return None,
        };
        Some(Self::special(code))
    }
}

/// ステータスラインの showcmd 表示 (§6) はこの表現をそのまま連結する。
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl
            && let KeyCode::Char(c) = self.code
        {
            return write!(f, "<C-{c}>");
        }
        match self.code {
            KeyCode::Char(' ') => f.write_str("<Space>"),
            KeyCode::Char('<') => f.write_str("<lt>"),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::Esc => f.write_str("<Esc>"),
            KeyCode::Enter => f.write_str("<CR>"),
            KeyCode::Backspace => f.write_str("<BS>"),
            KeyCode::Tab => f.write_str("<Tab>"),
            KeyCode::BackTab => f.write_str("<S-Tab>"),
            KeyCode::Up => f.write_str("<Up>"),
            KeyCode::Down => f.write_str("<Down>"),
            KeyCode::Left => f.write_str("<Left>"),
            KeyCode::Right => f.write_str("<Right>"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyParseError {
    /// `<` が `>` で閉じられていない。
    UnterminatedAngle(String),
    /// `<...>` の中身が未知の名前。
    UnknownKey(String),
}

impl fmt::Display for KeyParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnterminatedAngle(s) => write!(f, "'<' が閉じられていません: {s}"),
            Self::UnknownKey(s) => write!(f, "未知のキー名: <{s}>"),
        }
    }
}

impl std::error::Error for KeyParseError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 文字列は1文字ずつのキーになる() {
        assert_eq!(
            Key::parse_seq("gg").unwrap(),
            vec![Key::char('g'), Key::char('g')]
        );
    }

    #[test]
    fn 特殊キー記法を解釈する() {
        assert_eq!(
            Key::parse_seq("<Esc>").unwrap(),
            vec![Key::special(KeyCode::Esc)]
        );
        assert_eq!(Key::parse_seq("<C-v>").unwrap(), vec![Key::ctrl('v')]);
        assert_eq!(Key::parse_seq("<Space>").unwrap(), vec![Key::char(' ')]);
    }

    #[test]
    fn 文字と特殊キーを混在できる() {
        assert_eq!(
            Key::parse_seq("d<C-r>").unwrap(),
            vec![Key::char('d'), Key::ctrl('r')]
        );
    }

    #[test]
    fn 壊れた記法はエラーになる() {
        assert!(matches!(
            Key::parse_seq("<Esc"),
            Err(KeyParseError::UnterminatedAngle(_))
        ));
        assert!(matches!(
            Key::parse_seq("<Nope>"),
            Err(KeyParseError::UnknownKey(_))
        ));
    }

    #[test]
    fn 表示は記法に往復する() {
        for s in ["j", "<Esc>", "<C-v>", "<Space>", "<CR>", "<BS>", "<Tab>"] {
            let keys = Key::parse_seq(s).unwrap();
            assert_eq!(keys[0].to_string(), s);
        }
    }

    #[test]
    fn 数字キーを判定できる() {
        assert_eq!(Key::char('7').digit(), Some(7));
        assert_eq!(Key::char('j').digit(), None);
        // Ctrl 付きはカウントにしない
        assert_eq!(Key::ctrl('7').digit(), None);
    }
}
