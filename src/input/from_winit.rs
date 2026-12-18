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
    let ctrl = modifiers.control_key();
    let code = match &event.logical_key {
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
    if event.state != ElementState::Pressed || modifiers.control_key() {
        return None;
    }
    let text = event.text.as_deref()?;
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

    #[test]
    fn 制御文字はctrl押下時に英字へ戻る() {
        assert_eq!(normalize_control('\u{12}', true), 'r');
        assert_eq!(normalize_control('\u{16}', true), 'v');
    }

    #[test]
    fn ctrlなしでは変換しない() {
        assert_eq!(normalize_control('r', false), 'r');
        // 制御文字が ctrl なしで来ることはないが、触らないことを固定しておく
        assert_eq!(normalize_control('\u{12}', false), '\u{12}');
    }
}
