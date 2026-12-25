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

#[test]
fn コマンドもrunから実行できる() {
    let mut editor = editor_with_rects(1);
    editor.run(Action::Ex("fill #ff0000".into())).unwrap();
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().style.fill,
        Some(Color::from_rgb8(255, 0, 0))
    );
    let error = editor.run(Action::Ex("nosuch".into())).unwrap_err();
    assert_eq!(error.to_string(), "unknown command: nosuch");
}

#[test]
fn キーに引数付きの操作を割り当てられる() {
    // M10 で設定ファイルから `:fill #f00` のような操作をキーに割り当てる入口。
    let mut keymap = Keymap::default();
    keymap
        .bind(
            Mode::Normal,
            "<C-f>",
            Bind::Action(Action::Ex("fill #ff0000".into())),
        )
        .unwrap();
    let mut editor = editor_with_rects(1);
    editor.parser = Parser::with_keymap(keymap);

    feed(&mut editor, "<C-f>");
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().style.fill,
        Some(Color::from_rgb8(255, 0, 0))
    );
    // 1回の操作なので u 一回で戻る
    feed(&mut editor, "u");
    assert_eq!(editor.document.nth_leaf(0).unwrap().style.fill, None);
}

#[test]
fn マクロの再生もrunから呼べる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qai2l<Space><Esc>jq");
    assert_eq!(editor.document.leaf_count(), 1);
    editor
        .run(Action::PlayMacro {
            register: 'a',
            count: 2,
        })
        .unwrap();
    assert_eq!(editor.document.leaf_count(), 3);
    assert!(
        editor
            .run(Action::PlayMacro {
                register: 'z',
                count: 1
            })
            .is_err()
    );
}
