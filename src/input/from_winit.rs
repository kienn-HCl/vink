//! winit のキーイベントを内部表現へ落とす境界。
//!
//! ウィンドウシステム依存の型に触れるのはここだけに閉じる (§2)。

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::key::{Key, KeyCode};

/// 押下イベントを内部表現に変換する。解釈できないキーは `None`。
pub fn translate(event: &KeyEvent, modifiers: ModifiersState) -> Option<Key> {
    if event.state != ElementState::Pressed {
        return None;
    }
    translate_key(&event.logical_key, modifiers)
}

/// 押されたキーの値だけを見て変換する。`KeyEvent` は winit の外から作れないので、テストはこちらを呼ぶ。
fn translate_key(key: &WinitKey, modifiers: ModifiersState) -> Option<Key> {
    let ctrl = modifiers.control_key();
    let code = match key {
        WinitKey::Named(NamedKey::Escape) => KeyCode::Esc,
        WinitKey::Named(NamedKey::Enter) => KeyCode::Enter,
        WinitKey::Named(NamedKey::Backspace) => KeyCode::Backspace,
        WinitKey::Named(NamedKey::Tab) if modifiers.shift_key() => KeyCode::BackTab,
        WinitKey::Named(NamedKey::Tab) => KeyCode::Tab,
        WinitKey::Named(NamedKey::ArrowUp) => KeyCode::Up,
        WinitKey::Named(NamedKey::ArrowDown) => KeyCode::Down,
        WinitKey::Named(NamedKey::ArrowLeft) => KeyCode::Left,
        WinitKey::Named(NamedKey::ArrowRight) => KeyCode::Right,
        WinitKey::Named(NamedKey::Space) => KeyCode::Char(' '),
        WinitKey::Character(s) => {
            let mut chars = s.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            KeyCode::Char(normalize_control(c, ctrl))
        }
        _ => return None,
    };
    Some(Key { code, ctrl })
}

/// 1打鍵で複数の文字が届いたとき (デッドキーや Compose の合成)、その文字列を返す (M13)。
///
/// [`translate`] は1文字のキーしか扱わないので、こちらは文字列を受けるモードで文字として入れる。
pub fn multi_char_text(event: &KeyEvent, modifiers: ModifiersState) -> Option<&str> {
    if event.state != ElementState::Pressed {
        return None;
    }
    composed_text(event.text.as_deref()?, modifiers)
}

/// 届いた文字列が、文字として入れる複数の文字なら返す。
fn composed_text(text: &str, modifiers: ModifiersState) -> Option<&str> {
    if modifiers.control_key() {
        return None;
    }
    (text.chars().count() > 1 && !text.chars().any(char::is_control)).then_some(text)
}

/// Ctrl 押下時に C0 制御文字が届く環境があるので、元の英字に戻す。
///
/// 例: Ctrl-R が `\u{12}` として届いた場合に `r` とみなす。
fn normalize_control(c: char, ctrl: bool) -> char {
    if ctrl && ('\u{1}'..='\u{1a}').contains(&c) {
        (b'a' + (c as u8 - 1)) as char
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: ModifiersState = ModifiersState::empty();
    const CTRL: ModifiersState = ModifiersState::CONTROL;
    const SHIFT: ModifiersState = ModifiersState::SHIFT;

    fn character(text: &str) -> WinitKey {
        WinitKey::Character(text.into())
    }

    #[test]
    fn 特殊キーを内部表現に変換する() {
        let cases = [
            (NamedKey::Escape, NONE, KeyCode::Esc),
            (NamedKey::Enter, NONE, KeyCode::Enter),
            (NamedKey::Backspace, NONE, KeyCode::Backspace),
            (NamedKey::Tab, NONE, KeyCode::Tab),
            (NamedKey::Tab, SHIFT, KeyCode::BackTab),
            (NamedKey::ArrowUp, NONE, KeyCode::Up),
            (NamedKey::ArrowDown, NONE, KeyCode::Down),
            (NamedKey::ArrowLeft, NONE, KeyCode::Left),
            (NamedKey::ArrowRight, NONE, KeyCode::Right),
            (NamedKey::Space, NONE, KeyCode::Char(' ')),
        ];
        for (named, modifiers, code) in cases {
            assert_eq!(
                translate_key(&WinitKey::Named(named), modifiers),
                Some(Key { code, ctrl: false }),
                "{named:?} {modifiers:?}"
            );
        }
    }

    /// Ctrl を押すと英字の代わりに C0 制御文字が届く環境がある (`\u{12}` は Ctrl-R)。
    #[test]
    fn 文字のキーを内部表現に変換する() {
        let cases = [
            ("j", NONE, 'j', false),
            ("G", SHIFT, 'G', false),
            ("$", SHIFT, '$', false),
            ("あ", NONE, 'あ', false),
            ("r", CTRL, 'r', true),
            ("\u{1}", CTRL, 'a', true),
            ("\u{12}", CTRL, 'r', true),
            ("\u{1a}", CTRL, 'z', true),
            // Ctrl なしなら、制御文字でもそのまま通す。
            ("\u{12}", NONE, '\u{12}', false),
        ];
        for (text, modifiers, c, ctrl) in cases {
            assert_eq!(
                translate_key(&character(text), modifiers),
                Some(Key {
                    code: KeyCode::Char(c),
                    ctrl
                }),
                "{text:?} {modifiers:?}"
            );
        }
    }

    #[test]
    fn 扱わないキーは変換しない() {
        for key in [
            WinitKey::Named(NamedKey::Shift),
            WinitKey::Named(NamedKey::F1),
            WinitKey::Dead(Some('´')),
            character("´e"),
        ] {
            assert_eq!(translate_key(&key, NONE), None, "{key:?}");
        }
    }

    #[test]
    fn 合成で届いた複数の文字だけを文字列として返す() {
        let cases = [
            ("´e", NONE, Some("´e")),
            ("´E", SHIFT, Some("´E")),
            // 1文字は `translate` が扱う。
            ("e", NONE, None),
            ("é", NONE, None),
            ("´e", CTRL, None),
            ("\r\n", NONE, None),
        ];
        for (text, modifiers, expected) in cases {
            assert_eq!(
                composed_text(text, modifiers),
                expected,
                "{text:?} {modifiers:?}"
            );
        }
    }
}
