//! 文字 (M13)。置く・打つ・フォントと大きさ・変形・IME。

use super::*;

fn texts(editor: &Editor) -> Vec<Text> {
    editor
        .document
        .objects()
        .filter_map(|object| match &object.shape {
            Shape::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn textでカーソルの位置に置く() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, ":text こんにちは 世界<CR>");
    assert!(editor.message().is_none(), "{:?}", editor.message());

    let placed = texts(&editor);
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].content, "こんにちは 世界");
    assert_eq!(placed[0].family, BUNDLED_FAMILY);
    assert_eq!(placed[0].size, crate::text::DEFAULT_SIZE);
    let leaf = editor.document.leaves().next().unwrap();
    assert_eq!(
        leaf.anchor(),
        Point::new(80.0, 80.0),
        "代表点はベースラインの始まり"
    );
    assert!(leaf.end_point().x > 80.0, "末尾はベースラインの終わり");

    // 色は塗り。既定のペンは線だけなので、線の色を塗りへ回す。
    let style = editor.document.objects().next().unwrap().style;
    assert_eq!(style.fill, editor.default_style.stroke);
    assert_eq!(style.stroke, None);

    feed(&mut editor, "u");
    assert!(texts(&editor).is_empty());
}

#[test]
fn 本文の無いtextはエラー() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, ":text<CR>");
    assert!(has_error(&editor));
    assert!(!editor.is_modified());
}

#[test]
fn ペンのフォントと大きさで置く() {
    let mut editor = editor_at(80.0, 80.0);
    feed(
        &mut editor,
        ":set fontsize=40<CR>:set font=noto sans jp<CR>",
    );
    assert!(editor.message().is_none(), "{:?}", editor.message());
    assert_eq!(
        editor.text_font, BUNDLED_FAMILY,
        "表記は見つかった名前に揃える"
    );
    feed(&mut editor, ":set fill=#ff0000<CR>:text a<CR>");

    let text = &texts(&editor)[0];
    assert_eq!(text.size, 40.0);
    let style = editor.document.objects().next().unwrap().style;
    assert_eq!(
        style.fill, editor.default_style.fill,
        "塗りのペンがあればそれを使う"
    );

    for bad in [":set font=no such font<CR>", ":set fontsize=0<CR>"] {
        feed(&mut editor, bad);
        assert!(has_error(&editor), "{bad}");
    }
    assert_eq!(editor.text_size, 40.0);
}

#[test]
fn fontsizeは対象の文字に効きドットで繰り返せる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, ":text abc<CR>");
    editor.cursor = Point::new(80.0, 160.0);
    feed(&mut editor, ":text def<CR>");

    editor.cursor = Point::new(80.0, 80.0);
    feed(&mut editor, ":fontsize 48<CR>");
    assert!(editor.message().is_none(), "{:?}", editor.message());
    editor.cursor = Point::new(80.0, 160.0);
    feed(&mut editor, ".");
    assert!(texts(&editor).iter().all(|t| t.size == 48.0));

    feed(&mut editor, "u");
    assert_eq!(texts(&editor)[1].size, crate::text::DEFAULT_SIZE);
}

#[test]
fn 文字の無い対象にfontはエラーで何も変えない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i4l<Space><Esc>");
    feed(&mut editor, ":font Noto Sans JP<CR>");
    assert!(has_error(&editor));
    feed(&mut editor, ":font no such font<CR>");
    assert!(has_error(&editor));
}

#[test]
fn 同じフォントを指しても履歴に積まない() {
    let dir = TempDir::new();
    let mut editor = editor_at(80.0, 80.0);
    let path = dir.join("same-font.svg");
    feed(
        &mut editor,
        &format!(":text abc<CR>:w {}<CR>", path.display()),
    );
    assert!(!editor.is_modified());
    feed(&mut editor, &format!(":font {BUNDLED_FAMILY}<CR>"));
    assert!(editor.message().is_none(), "{:?}", editor.message());
    assert!(!editor.is_modified());
}

#[test]
fn 字の箱の中ならどこでも掴める() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, ":text abcdef<CR>");
    // ベースラインより少し上、字と字の間あたり。
    editor.cursor = Point::new(96.0, 72.0);
    feed(&mut editor, "x");
    assert!(editor.message().is_none(), "{:?}", editor.message());
    assert!(texts(&editor).is_empty());
}

#[test]
fn 文字はwとeで指せる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, ":text abc<CR>");
    let end = editor.document.leaves().next().unwrap().end_point();
    editor.cursor = Point::new(0.0, 0.0);
    feed(&mut editor, "w");
    assert_eq!(editor.cursor, Point::new(80.0, 80.0));
    feed(&mut editor, "e");
    // カーソルはグリッドに吸着するので、末尾に最も近い交点。
    assert!((editor.cursor.x - end.x).abs() <= editor.grid / 2.0 + 1e-9);
}

#[test]
fn 文字を動かし回し伸ばしても大きさの値は変えない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, ":text abc<CR>");
    feed(&mut editor, "m4l<CR>");
    assert_eq!(
        editor.document.leaves().next().unwrap().anchor(),
        Point::new(112.0, 80.0)
    );

    feed(&mut editor, "r90l<CR>");
    let leaf = editor.document.leaves().next().unwrap();
    assert!(
        close(leaf.anchor(), Point::new(112.0, 80.0)),
        "{:?}",
        leaf.anchor()
    );
    let end = leaf.end_point();
    assert!(
        (end.x - 112.0).abs() < 1e-6 && end.y > 80.0,
        "下向きに並ぶ: {end:?}"
    );

    let before = editor.document.leaves().next().unwrap().bounding_box();
    feed(&mut editor, ":scale 200%<CR>");
    let after = editor.document.leaves().next().unwrap().bounding_box();
    assert!((after.height() - before.height() * 2.0).abs() < 1e-6);
    assert_eq!(
        texts(&editor)[0].size,
        crate::text::DEFAULT_SIZE,
        "伸びは変換に入る"
    );
}

#[test]
fn imeで確定した文字はコマンドラインに入る() {
    let mut editor = editor_at(80.0, 80.0);
    editor.feed_text("無視される");
    assert!(!editor.accepts_text(), "ノーマルモードでは受けない");

    feed(&mut editor, ":text ");
    assert!(editor.accepts_text());
    editor.set_preedit("にほん");
    assert_eq!(editor.command_preedit(), "にほん");
    editor.feed_text("日本");
    assert_eq!(
        editor.command_preedit(),
        "",
        "確定すると変換中の文字は消える"
    );
    feed(&mut editor, "語<CR>");

    assert_eq!(texts(&editor)[0].content, "日本語");
    assert!(!editor.accepts_text());
}

#[test]
fn tでカーソルの位置から打ちescで置く() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "t");
    assert_eq!(editor.mode(), Mode::Text);
    assert!(editor.accepts_text());
    feed(&mut editor, "hjkl w<Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
    assert!(!editor.accepts_text());
    assert_eq!(
        editor.cursor,
        Point::new(80.0, 80.0),
        "打つ字でカーソルは動かない"
    );

    let placed = texts(&editor);
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].content, "hjkl w");
    assert_eq!(
        editor.document.leaves().next().unwrap().anchor(),
        Point::new(80.0, 80.0)
    );
    feed(&mut editor, "u");
    assert!(texts(&editor).is_empty(), "打った文字は undo 1回で消える");
}

#[test]
fn 文字の上でtを押しても新しい文字になる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "tabc<Esc>");
    editor.cursor = Point::new(88.0, 80.0);
    feed(&mut editor, "txyz<Esc>");
    let placed = texts(&editor);
    assert_eq!(placed.len(), 2, "ずらして重ねられる");
    assert_eq!(placed[0].content, "abc");
    assert_eq!(placed[1].content, "xyz");
}

#[test]
fn 何も打たずに抜ければ何も置かない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "tab<BS><BS><Esc>");
    assert!(texts(&editor).is_empty());
    assert!(!editor.is_modified());
}

#[test]
fn 打つ位置を左右に動かして途中に足し消す() {
    let mut editor = editor_at(80.0, 80.0);
    feed(
        &mut editor,
        "tace<Left>d<Left><Left>b<Right><Right><BS><Esc>",
    );
    assert_eq!(texts(&editor)[0].content, "abce");

    // 左右の端より先へは行かない。多バイトの字もまたぐ。
    feed(
        &mut editor,
        "t日本<Left><Left><Left>x<Right><Right><Right>y<Esc>",
    );
    assert_eq!(texts(&editor)[1].content, "x日本y");
}

#[test]
fn enterは同じ文字の中の改行() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "tab<CR>cd<Esc>");
    let placed = texts(&editor);
    assert_eq!(placed.len(), 1, "改行しても1つの文字");
    assert_eq!(placed[0].content, "ab\ncd");
    let one_line = crate::text::layout("ab", BUNDLED_FAMILY, crate::text::DEFAULT_SIZE).bounds;
    let bounds = placed[0].local_bounds();
    assert!(
        bounds.height() > one_line.height() * 1.5,
        "2行ぶんの高さ: {bounds:?}"
    );
}

#[test]
fn 打つ位置は改行のあとの行の頭へ移る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "tab");
    let first = editor.typing_preview().unwrap().caret;
    assert!(first.x > 0.0 && first.y == 0.0, "{first:?}");
    feed(&mut editor, "<CR>");
    let second = editor.typing_preview().unwrap().caret;
    assert_eq!(second.x, 0.0);
    assert!(second.y > 0.0, "次の行のベースライン: {second:?}");
    assert_eq!(
        editor.typing_caret().unwrap(),
        Point::new(80.0, 80.0 + second.y),
        "キャンバス座標の打つ位置"
    );
}

#[test]
fn 打っているあいだimeの文字を受ける() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "ta");
    editor.set_preedit("にほん");
    let preview = editor.typing_preview().unwrap();
    assert_eq!(preview.text.content, "aにほん", "変換中の字も見せる");
    let (start, end, _) = preview.preedit.expect("下線の範囲");
    assert!(start > 0.0 && end > start && preview.caret.x == end);

    editor.feed_text("日本");
    editor.set_preedit("");
    assert!(editor.typing_preview().unwrap().preedit.is_none());
    feed(&mut editor, "<Esc>");
    assert_eq!(texts(&editor)[0].content, "a日本");
}

#[test]
fn 打った文字はマクロで繰り返せる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "qatq");
    editor.feed_text("あ");
    feed(&mut editor, "<Esc>q");
    editor.cursor = Point::new(80.0, 160.0);
    feed(&mut editor, "@a");
    let texts = texts(&editor);
    assert_eq!(texts.len(), 2);
    assert!(texts.iter().all(|t| t.content == "qあ"), "{texts:?}");
}

/// `abc` を (80, 80) に置き、カーソルを字の上へ置いたエディタ。
fn editor_with_abc() -> Editor {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, ":text abc<CR>");
    editor.cursor = Point::new(84.0, 76.0);
    editor
}

#[test]
fn aで文字の末尾から打ち足す() {
    let mut editor = editor_with_abc();
    feed(&mut editor, "a");
    assert_eq!(editor.mode(), Mode::Text);
    let id = editor.document.objects().next().unwrap().id;
    assert_eq!(
        editor.typing_target(),
        Some(id),
        "打っているあいだ元の文字は描かない"
    );
    feed(&mut editor, "de<Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
    let placed = texts(&editor);
    assert_eq!(placed.len(), 1, "新しい文字は増えない");
    assert_eq!(placed[0].content, "abcde");
    assert!(close(
        placed[0].affine * Point::ORIGIN,
        Point::new(80.0, 80.0)
    ));
    assert_eq!(editor.typing_target(), None);

    feed(&mut editor, "u");
    assert_eq!(texts(&editor)[0].content, "abc", "書き換えは1回の undo");
}

#[test]
fn aで打つ位置を動かして途中に足す() {
    let mut editor = editor_with_abc();
    feed(&mut editor, "a<Left><Left>X<BS>Y<Esc>");
    assert_eq!(texts(&editor)[0].content, "aYbc");
}

#[test]
fn aで何も変えずに抜ければ履歴に積まない() {
    let mut editor = editor_with_abc();
    feed(&mut editor, ":w! /dev/null<CR>");
    let saved = editor.is_modified();
    feed(&mut editor, "a<Esc>");
    assert_eq!(editor.is_modified(), saved);
    feed(&mut editor, "u");
    assert!(texts(&editor).is_empty(), "u は :text を取り消す");
}

#[test]
fn 何も無ければaはエラー() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "a");
    assert!(has_error(&editor));
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn ccで文字を空にして打ち直す() {
    let mut editor = editor_with_abc();
    feed(&mut editor, ":fill #ff0000<CR>");
    let before = texts(&editor)[0].clone();
    let style = editor.document.objects().next().unwrap().style;
    feed(&mut editor, "cc");
    assert_eq!(editor.mode(), Mode::Text);
    assert_eq!(editor.typing_preview().unwrap().text.content, "");
    feed(&mut editor, "xyz<Esc>");
    let after = texts(&editor);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].content, "xyz");
    assert_eq!(after[0].affine, before.affine, "置き場所はそのまま");
    assert_eq!(after[0].size, before.size);
    assert_eq!(
        editor.document.objects().next().unwrap().style,
        style,
        "色もそのまま"
    );

    feed(&mut editor, "u");
    assert_eq!(texts(&editor)[0].content, "abc");
}

#[test]
fn 打ち直して空のまま抜ければ文字を消す() {
    let mut editor = editor_with_abc();
    feed(&mut editor, "cc<Esc>");
    assert!(texts(&editor).is_empty());
    feed(&mut editor, "u");
    assert_eq!(texts(&editor)[0].content, "abc");
}

#[test]
fn ビジュアルで選んだ文字をcで打ち直す() {
    let mut editor = editor_with_abc();
    feed(&mut editor, "v");
    assert_eq!(editor.mode(), Mode::Visual);
    feed(&mut editor, "c");
    assert_eq!(editor.mode(), Mode::Text);
    feed(&mut editor, "Z<Esc>");
    assert_eq!(texts(&editor)[0].content, "Z");
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn cは文字1つだけを対象にとる() {
    let mut editor = editor_with_abc();
    feed(&mut editor, ":text def<CR>");
    // 同じ場所に2つ重なっている。ビジュアルで両方を選ぶと打ち直せない。
    editor.cursor = Point::new(40.0, 40.0);
    feed(&mut editor, "<C-v>12l8j");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection().len(), 2);
    feed(&mut editor, "c");
    assert!(
        editor
            .message()
            .is_some_and(|m| m.is_error && m.text.contains("single")),
        "{:?}",
        editor.message()
    );
    assert_eq!(editor.mode(), Mode::Visual, "選択は残る");
}

#[test]
fn 打ち直しはドットで繰り返さない() {
    let mut editor = editor_with_abc();
    feed(&mut editor, ":fill #ff0000<CR>ccxyz<Esc>");
    editor.cursor = Point::new(200.0, 200.0);
    feed(&mut editor, ":text ghi<CR>");
    editor.cursor = Point::new(204.0, 196.0);
    // `.` は打ち直しではなく、その前の `:fill` を繰り返す。
    feed(&mut editor, ".");
    assert_eq!(editor.mode(), Mode::Normal);
    let contents: Vec<String> = texts(&editor).into_iter().map(|t| t.content).collect();
    assert_eq!(contents, ["xyz", "ghi"]);
    let ghi = editor.document.objects().nth(1).unwrap().style;
    let abc = editor.document.objects().next().unwrap().style;
    assert_eq!(ghi.fill, abc.fill);
}

#[test]
fn グループの中の文字にもaで打ち足す() {
    let mut editor = editor_with_abc();
    feed(&mut editor, ":group<CR>");
    let world_before = editor.document.leaves().next().unwrap().anchor();
    feed(&mut editor, "a!<Esc>");
    assert_eq!(texts(&editor)[0].content, "abc!");
    assert_eq!(
        editor.document.leaves().next().unwrap().anchor(),
        world_before
    );
}

#[test]
fn imeの文字もマクロに入る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "qa:text ");
    editor.feed_text("あい");
    feed(&mut editor, "<CR>q");
    editor.cursor = Point::new(80.0, 160.0);
    feed(&mut editor, "@a");
    let texts = texts(&editor);
    assert_eq!(texts.len(), 2);
    assert!(texts.iter().all(|t| t.content == "あい"));
}
