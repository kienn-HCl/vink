//! スタイルの指定 (§4.4): ペンの `:set` と、`:fill` `:stroke`。

use super::*;

#[test]
fn ペンはsetで変え以後に描くものへ効く() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, ":set stroke=#ff0000<CR>:set strokewidth=4<CR>");
    feed(&mut editor, ":set fill=#00ff00<CR>");
    assert_eq!(
        editor.default_style.stroke,
        Some(Color::from_rgb8(255, 0, 0))
    );
    assert_eq!(editor.default_style.stroke_width, 4.0);
    assert_eq!(editor.default_style.fill, Some(Color::from_rgb8(0, 255, 0)));
    assert!(!editor.is_modified(), "ペンはドキュメントの編集ではない");

    // 以後に描くものへ効く
    feed(&mut editor, "il<Space><Esc>");
    let style = editor.document.nth_leaf(0).unwrap().style;
    assert_eq!(style.stroke, Some(Color::from_rgb8(255, 0, 0)));
    assert_eq!(style.stroke_width, 4.0);
    assert_eq!(style.fill, Some(Color::from_rgb8(0, 255, 0)));

    feed(&mut editor, ":set fill=none<CR>");
    assert_eq!(editor.default_style.fill, None);
}

#[test]
fn ペンを変えても描いたばかりの図形は変わらない() {
    // 描いた直後はカーソルが図形の上にある。`:fill` がペンを兼ねていた頃は、
    // 次の色のつもりで描いたばかりの図形を塗り替えていた (§9)。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space><Esc>");
    feed(&mut editor, ":set stroke=#ff0000<CR>");
    assert_eq!(editor.document.nth_leaf(0).unwrap().style, Style::default());
}

#[test]
fn 対象がなければfillとstrokeはエラーになる() {
    let mut editor = editor_at(96.0, 96.0);
    for command in [":stroke #ff0000 4<CR>", ":fill #00ff00<CR>"] {
        feed(&mut editor, command);
        assert!(has_error(&editor), "{command}");
    }
    assert_eq!(editor.default_style, Style::default(), "ペンには落ちない");
}

#[test]
fn 線もnoneで無しにできる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, ":set stroke=none<CR>");
    assert_eq!(editor.default_style.stroke, None);
    feed(
        &mut editor,
        ":set fill=#ff0000<CR>i2l2j<Space>R2l2j<Space><Esc>",
    );
    assert_eq!(editor.document.nth_leaf(0).unwrap().style.stroke, None);
    // 既にあるものは :stroke で。色を戻せば線が付く。
    feed(&mut editor, "gg0w:stroke #00ff00 3<CR>");
    let style = editor.document.nth_leaf(0).unwrap().style;
    assert_eq!(style.stroke, Some(Color::from_rgb8(0, 255, 0)));
    assert_eq!(style.stroke_width, 3.0);
    feed(&mut editor, ":stroke none<CR>");
    assert_eq!(editor.document.nth_leaf(0).unwrap().style.stroke, None);
}

#[test]
fn ペンの不正な値はエラーになる() {
    let mut editor = editor_at(96.0, 96.0);
    for bad in [
        ":set fill=red<CR>",
        ":set stroke=red<CR>",
        ":set strokewidth=0<CR>",
        ":set strokewidth=abc<CR>",
    ] {
        feed(&mut editor, bad);
        assert!(has_error(&editor), "{bad}");
    }
    assert_eq!(editor.default_style, Style::default());
}

#[test]
fn 選択したオブジェクトのスタイルを変える() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, ":fill #00ff00<CR>");
    let style = editor.document.nth_leaf(0).unwrap().style;
    assert_eq!(style.fill, Some(Color::from_rgb8(0, 255, 0)));
    // 既定は変わらない
    assert_eq!(editor.default_style.fill, None);
}

#[test]
fn スタイル変更はundoで戻る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    let before = editor.document.nth_leaf(0).unwrap().style;

    feed(&mut editor, ":stroke #123456<CR>");
    assert_ne!(editor.document.nth_leaf(0).unwrap().style, before);
    feed(&mut editor, "u");
    assert_eq!(editor.document.nth_leaf(0).unwrap().style, before);
}

#[test]
fn 複数の対象には指定した属性だけを当てる() {
    // 以前は先頭の対象のスタイルに変更を当てた1つの値を全員に配っていたので、
    // 線の色だけ変えたつもりで線幅も塗りも揃ってしまった。
    let mut editor = editor_with_shapes(vec![
        Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0)),
        Shape::rect(Rect::new(296.0, 96.0, 360.0, 160.0)),
    ]);
    let thick_filled = Object {
        style: Style {
            stroke_width: 6.0,
            fill: Some(Color::from_rgb8(0, 0, 255)),
            ..Style::default()
        },
        ..editor.document.nth_leaf(1).unwrap().clone()
    };
    editor.document.replace_object(&thick_filled);

    // 2つを矩形で囲み、選択を持ったままコマンドラインへ入る。
    editor.cursor = Point::new(88.0, 88.0);
    feed(&mut editor, "<C-v>35l10j");
    assert_eq!(editor.selection().len(), 2);
    feed(&mut editor, ":stroke #ff0000<CR>");
    let styles: Vec<Style> = editor.document.objects().map(|o| o.style).collect();
    let red = Color::from_rgb8(255, 0, 0);
    assert_eq!(styles[0].stroke, Some(red));
    assert_eq!(styles[1].stroke, Some(red));
    assert_eq!(styles[0].stroke_width, 2.0, "線幅は各自のまま");
    assert_eq!(styles[1].stroke_width, 6.0, "線幅は各自のまま");
    assert_eq!(styles[0].fill, None, "塗りは各自のまま");
    assert_eq!(
        styles[1].fill,
        Some(Color::from_rgb8(0, 0, 255)),
        "塗りは各自のまま"
    );

    // 塗りだけを変えれば、線は各自のまま
    feed(&mut editor, "gv:fill #00ff00<CR>");
    let styles: Vec<Style> = editor.document.objects().map(|o| o.style).collect();
    assert_eq!(styles[1].stroke_width, 6.0);
    assert!(
        styles
            .iter()
            .all(|s| s.fill == Some(Color::from_rgb8(0, 255, 0)))
    );

    // undo で各自の元の値へ戻る
    feed(&mut editor, "uu");
    let styles: Vec<Style> = editor.document.objects().map(|o| o.style).collect();
    assert_eq!(styles[0], Style::default());
    assert_eq!(styles[1], thick_filled.style);
}

#[test]
fn 塗りなしを指定できる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, ":fill #00ff00<CR>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, ":fill none<CR>");
    assert_eq!(editor.document.nth_leaf(0).unwrap().style.fill, None);
}

#[test]
fn 不正な色はエラーになる() {
    let mut editor = editor_at(96.0, 96.0);
    for bad in [":fill #xyz<CR>", ":stroke red<CR>", ":stroke #12345<CR>"] {
        feed(&mut editor, bad);
        assert!(has_error(&editor), "{bad}");
    }
}

#[test]
fn 色の指定を読める() {
    assert_eq!(parse_color("#000000"), Some(Color::BLACK));
    assert_eq!(
        parse_color("#12abFF"),
        Some(Color::from_rgb8(0x12, 0xab, 0xff))
    );
    assert_eq!(parse_color("123456"), None, "# が要る");
    assert_eq!(parse_color("#1234567"), None, "桁が多い");
}
