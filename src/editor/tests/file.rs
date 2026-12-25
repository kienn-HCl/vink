//! ファイル (§4.4 の `:w` `:q` `:e`) と、ウィンドウを閉じる操作 (§6)。

use super::*;

#[test]
fn 保存先未指定のwはエラーになる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":w<CR>");
    assert!(has_error(&editor));
}

#[test]
fn qは未保存の変更があると拒否する() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    feed(&mut editor, ":q<CR>");
    assert!(!editor.should_quit());
    assert!(has_error(&editor));
}

#[test]
fn q強制は未保存でも終了する() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    feed(&mut editor, ":q!<CR>");
    assert!(editor.should_quit());
}

#[test]
fn 変更がなければqで終了する() {
    let mut editor = Editor::default();
    feed(&mut editor, ":q<CR>");
    assert!(editor.should_quit());
}

#[test]
fn wでsvgを書き出し保存先を覚える() {
    let dir = TempDir::new();
    let path = dir.join("w.svg");

    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    feed(&mut editor, &format!(":w {}<CR>", path.display()));

    assert!(editor.message().is_some_and(|m| !m.is_error));
    assert!(!editor.is_modified());
    assert_eq!(editor.document.file.as_deref(), Some(path.as_path()));

    let svg = std::fs::read_to_string(&path).unwrap();
    assert!(svg.contains("<path d=\"M80,80 L88,80 L96,80\""), "{svg}");

    // 2回目は引数なしで同じ場所に書ける
    feed(&mut editor, "il<Space><Esc>");
    feed(&mut editor, ":w<CR>");
    assert!(editor.message().is_some_and(|m| !m.is_error));
    assert_eq!(
        std::fs::read_to_string(&path)
            .unwrap()
            .matches("<path")
            .count(),
        2
    );
}

#[test]
fn wqは保存してから終了する() {
    let dir = TempDir::new();
    let path = dir.join("wq.svg");

    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    feed(&mut editor, &format!(":wq {}<CR>", path.display()));
    assert!(editor.should_quit());
    assert!(path.exists());
}

#[test]
fn 書き出しに失敗したらwqでも終了しない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    // 存在しないディレクトリの下には書けない
    feed(&mut editor, ":wq /nonexistent-dir-for-vink/out.svg<CR>");
    assert!(!editor.should_quit());
    assert!(has_error(&editor));
}

#[test]
fn 別の既存ファイルへのwは拒否して中身を変えない() {
    let dir = TempDir::new();
    let path = dir.join("w-existing.svg");
    let original = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
    std::fs::write(&path, original).unwrap();

    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    feed(&mut editor, &format!(":w {}<CR>", path.display()));

    let message = editor.message().expect("エラーが出る");
    assert!(message.is_error);
    assert_eq!(message.text, "file exists: use :w! to overwrite");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert_eq!(editor.document.file, None, "保存先を覚えない");
    assert!(editor.is_modified(), "未保存のまま");
}

#[test]
fn 感嘆符付きのwは既存ファイルを上書きする() {
    let dir = TempDir::new();
    for (command, quits) in [("w!", false), ("wq!", true), ("x!", true)] {
        let path = dir.join("w-force.svg");
        std::fs::write(&path, "old").unwrap();

        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, &format!(":{} {}<CR>", command, path.display()));

        assert!(
            editor.message().is_some_and(|m| !m.is_error),
            "{command}: {:?}",
            editor.message()
        );
        assert!(
            std::fs::read_to_string(&path).unwrap().contains("<path"),
            "{command}"
        );
        assert_eq!(editor.should_quit(), quits, "{command}");
    }
}

#[test]
fn 別の既存ファイルへのwqとxは拒否して終了しない() {
    let dir = TempDir::new();
    for command in ["wq", "x"] {
        let path = dir.join("w-reject.svg");
        std::fs::write(&path, "old").unwrap();

        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, &format!(":{} {}<CR>", command, path.display()));

        assert!(!editor.should_quit(), "{command}");
        let message = editor.message().expect("エラーが出る");
        assert!(message.is_error);
        assert_eq!(message.text, "file exists: use :w! to overwrite");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    }
}

#[test]
fn 開いているのと同じファイルと新しい名前へはwで書ける() {
    let dir = TempDir::new();

    let path = dir.join("same.svg");
    std::fs::write(
        &path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path d="M0,0 L10,10" stroke="#000000"/></svg>"##,
    )
    .unwrap();

    let mut editor = Editor::default();
    feed(&mut editor, &format!(":e {}<CR>", path.display()));
    assert!(
        editor.message().is_some_and(|m| !m.is_error),
        "{:?}",
        editor.message()
    );

    // 引数なしの :w は開いているファイルへ書く。
    feed(&mut editor, ":w<CR>");
    assert!(
        editor.message().is_some_and(|m| !m.is_error),
        "{:?}",
        editor.message()
    );

    // ./ を挟んでも同じファイル。
    let dotted = dir.join(".").join(path.file_name().unwrap());
    feed(&mut editor, &format!(":w {}<CR>", dotted.display()));
    assert!(
        editor.message().is_some_and(|m| !m.is_error),
        "{:?}",
        editor.message()
    );

    // 新しい名前へは上書きの確認を出さない。
    let fresh = dir.join("fresh.svg");
    feed(&mut editor, &format!(":w {}<CR>", fresh.display()));
    assert!(
        editor.message().is_some_and(|m| !m.is_error),
        "{:?}",
        editor.message()
    );
    assert!(fresh.exists());
}

#[test]
fn 未保存の変更があればeとenewは拒否し感嘆符で通る() {
    let dir = TempDir::new();
    let path = dir.file(
        "other.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"/>"##,
    );
    for (command, argument) in [
        ("e", format!(" {}", path.display())),
        ("enew", String::new()),
    ] {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i2l<Space><Esc>");
        feed(&mut editor, &format!(":{command}{argument}<CR>"));
        assert!(
            message(&editor).unwrap().starts_with("unsaved changes"),
            "{command}"
        );
        assert_eq!(editor.document.leaf_count(), 1, "{command}: 何も変えない");

        feed(&mut editor, &format!(":{command}!{argument}<CR>"));
        assert!(!has_error(&editor), "{command}!");
        assert_eq!(editor.document.leaf_count(), 0, "{command}!");
        assert!(!editor.is_modified(), "{command}!");
    }
}

#[test]
fn eは飛ばした要素の数を知らせる() {
    let dir = TempDir::new();
    let path = dir.join("e-skip.svg");
    std::fs::write(
        &path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <use href="#a"/>
             <defs><linearGradient id="g"/></defs>
             <path d="M0,0 L10,10" stroke="#000000"/>
           </svg>"##,
    )
    .unwrap();

    let mut editor = Editor::default();
    feed(&mut editor, &format!(":e {}<CR>", path.display()));
    let message = editor.message().expect("知らせが出る");
    assert!(!message.is_error, "{}", message.text);
    assert_eq!(
        message.text,
        format!("read 1 object(s), 2 element(s) skipped: {}", path.display())
    );

    // 飛ばしたものが無ければ今までどおり。
    let clean = dir.join("e-clean.svg");
    std::fs::write(
        &clean,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <path d="M0,0 L10,10" stroke="#000000"/>
           </svg>"##,
    )
    .unwrap();
    feed(&mut editor, &format!(":e {}<CR>", clean.display()));
    let message = editor.message().expect("知らせが出る");
    assert_eq!(
        message.text,
        format!("read 1 object(s): {}", clean.display())
    );
}

const CLOSE_ERROR: &str = "unsaved changes: close again to discard, :wq to save";

#[test]
fn 未保存の変更は1回目で止まり2回目で通る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    assert!(!editor.request_close());
    let message = editor.message().expect("エラーが出る");
    assert!(message.is_error);
    assert_eq!(message.text, CLOSE_ERROR);
    assert!(editor.request_close());
}

#[test]
fn 閉じる操作のあいだに打鍵があれば数え直す() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    assert!(!editor.request_close());
    feed(&mut editor, "h");
    assert!(!editor.request_close(), "打鍵で数え直す");
    assert!(editor.request_close());
}

#[test]
fn 閉じる操作のあいだに文字入力があれば数え直す() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "t");
    editor.feed_text("あ");
    assert!(!editor.request_close());
    editor.feed_text("い");
    assert!(!editor.request_close(), "文字入力で数え直す");
    assert!(editor.request_close());
}

#[test]
fn マクロ再生の途中の打鍵では閉じる操作を数え直さない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "qahq");
    feed(&mut editor, "il<Space>l<Space><Esc>");
    assert!(!editor.request_close());
    editor
        .run(Action::PlayMacro {
            register: 'a',
            count: 1,
        })
        .unwrap();
    assert!(editor.request_close(), "再生の打鍵では数え直さない");
}

#[test]
fn 保存したあとは閉じる操作が1回で通る() {
    let dir = TempDir::new();
    let path = dir.join("close-w.svg");

    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>");
    feed(&mut editor, &format!(":w {}<CR>", path.display()));
    assert!(editor.request_close());
}

#[test]
fn ドローで点を打っていなければ閉じる操作は通る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i");
    assert_eq!(editor.mode(), Mode::Draw);
    assert!(editor.request_close());
}

#[test]
fn ドローで点を打っていれば閉じる操作は止まりモードを保つ() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i2l<Space>");
    assert!(!editor.request_close());
    assert_eq!(editor.mode(), Mode::Draw);
    assert_eq!(editor.draw().unwrap().points.len(), 2);
    assert!(editor.request_close());
}

#[test]
fn テキストで打っていなければ閉じる操作は通る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "t");
    assert_eq!(editor.mode(), Mode::Text);
    assert!(editor.request_close());
}

#[test]
fn テキストで打った字があれば閉じる操作は止まりモードを保つ() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "tab");
    assert!(!editor.request_close());
    assert_eq!(editor.mode(), Mode::Text);
    assert!(editor.request_close());
}

#[test]
fn 既存の文字は本文が変わったときだけ閉じる操作を止める() {
    let text = Text::at(
        Point::new(80.0, 80.0),
        "abc".to_owned(),
        crate::text::BUNDLED_FAMILY.to_owned(),
        crate::text::DEFAULT_SIZE,
    );
    let mut editor = editor_with_shapes(vec![Shape::Text(text)]);
    editor.cursor = Point::new(84.0, 76.0);
    feed(&mut editor, "a");
    assert_eq!(editor.mode(), Mode::Text);
    assert!(editor.request_close(), "本文が変わっていない");
    feed(&mut editor, "x");
    assert!(!editor.request_close());
    feed(&mut editor, "<BS>");
    assert!(editor.request_close(), "元の本文に戻った");
}

#[test]
fn 変形中は閉じる操作を止めモードを保つ() {
    let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(80.0, 80.0, 160.0, 160.0))]);
    editor.cursor = Point::new(80.0, 80.0);
    feed(&mut editor, "m");
    assert_eq!(editor.mode(), Mode::Transform);
    assert!(!editor.request_close());
    assert_eq!(editor.mode(), Mode::Transform);
    assert!(editor.request_close());
}

#[test]
fn 点の編集中は閉じる操作を止めモードを保つ() {
    let mut path = BezPath::new();
    path.move_to((80.0, 80.0));
    path.line_to((160.0, 80.0));
    let mut editor = editor_with_shapes(vec![Shape::Path(path)]);
    editor.cursor = Point::new(80.0, 80.0);
    feed(&mut editor, "B");
    assert_eq!(editor.mode(), Mode::Points);
    assert!(editor.hints().is_some(), "ラベルが出ている");
    assert!(!editor.request_close());
    assert_eq!(editor.mode(), Mode::Points);
    assert!(editor.hints().is_some(), "ヒントは残る");
    assert!(editor.request_close());
}

#[test]
fn コマンドラインに打ちかけの文字列は数えない() {
    let mut editor = Editor::default();
    feed(&mut editor, ":w foo.svg");
    assert_eq!(editor.mode(), Mode::Command);
    assert!(editor.request_close());
    assert_eq!(editor.mode(), Mode::Command);
}

#[test]
fn ポップアップが開いていても閉じる操作の規則は同じ() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space>l<Space><Esc>:set fill=<CR>");
    assert!(editor.popup().is_some());
    assert!(!editor.request_close());
    assert!(editor.popup().is_some(), "ポップアップは残る");
    assert!(editor.request_close());
}

#[test]
fn ヒントが開いていても閉じる操作の規則は同じ() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i2l<Space><Esc>");
    feed(&mut editor, "f");
    assert!(editor.hints().is_some());
    assert!(!editor.request_close());
    assert!(editor.hints().is_some(), "ヒントは残る");
    assert!(editor.request_close());
}

#[test]
fn 変更がなければヒントが開いていても閉じる操作は通る() {
    let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(80.0, 80.0, 160.0, 160.0))]);
    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "f");
    assert!(editor.hints().is_some());
    assert!(editor.request_close());
    assert!(editor.hints().is_some());
}
