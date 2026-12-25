//! `Editor::run(Action)` (§5)。

use super::*;

#[test]
fn runはエラーを戻り値で返し表示しない() {
    let mut editor = editor_at(400.0, 400.0);
    let result = editor.run(Action::Simple {
        action: SimpleAction::DeleteUnderCursor,
        count: 1,
    });
    assert!(result.is_err());
    assert!(editor.message().is_none(), "表示は呼び出し側の役目");

    // 打鍵から呼べば feed_key がステータスラインに出す
    feed(&mut editor, "x");
    assert!(has_error(&editor));
}

#[test]
fn runで知らせも返る() {
    let mut editor = editor_with_rects(1);
    let result = editor.run(Action::Operate {
        operator: Operator::Yank,
        target: Target::Implicit,
        count: 1,
    });
    assert_eq!(result, Ok(Some("yanked 1 object(s)".to_owned())));
}
