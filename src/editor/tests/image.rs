//! 画像の配置と変形、下敷き (M12)。

use super::*;

fn image_count(editor: &Editor) -> usize {
    editor
        .document
        .objects()
        .filter(|object| matches!(object.shape, Shape::Image(_)))
        .count()
}

fn first_leaf(editor: &Editor) -> (Point, Point) {
    let leaf = editor.document.leaves().next().expect("葉がある");
    (leaf.anchor(), leaf.end_point())
}

#[test]
fn imageはカーソルを左上にして置きundoで消える() {
    let dir = TempDir::new();
    let path = dir.file("place.png", png(32, 24));
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":image {}<CR>", path.display()));

    let message = editor.message().expect("知らせが出る");
    assert!(!message.is_error, "{}", message.text);
    assert!(message.text.contains("32x24"), "{}", message.text);
    assert_eq!(image_count(&editor), 1);
    assert_eq!(
        first_leaf(&editor),
        (Point::new(80.0, 80.0), Point::new(112.0, 104.0)),
        "代表点は左上、末尾は右下。1 画素がキャンバスの 1 単位"
    );
    assert!(editor.is_modified());

    feed(&mut editor, "u");
    assert_eq!(image_count(&editor), 0);
}

#[test]
fn 読めないファイルはエラーで何も置かない() {
    let dir = TempDir::new();
    let path = dir.join("not-image.png");
    std::fs::write(&path, b"plain text").unwrap();
    let mut editor = editor_at(80.0, 80.0);

    for command in [
        format!(":image {}<CR>", path.display()),
        ":image /nonexistent/vink.png<CR>".to_owned(),
        ":image<CR>".to_owned(),
    ] {
        feed(&mut editor, &command);
        assert!(has_error(&editor), "{command}");
    }
    assert_eq!(editor.document.leaf_count(), 0);
    assert!(!editor.is_modified());
}

#[test]
fn 画像は縁で掴んで動かせる() {
    let dir = TempDir::new();
    let path = dir.file("move.png", png(32, 24));
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":image {}<CR>", path.display()));

    feed(&mut editor, "m4l<CR>");
    assert_eq!(first_leaf(&editor).0, Point::new(112.0, 80.0));
}

#[test]
fn 画像の中ほどでは掴まない() {
    let dir = TempDir::new();
    // 塗った図形と同じく縁だけで当たる。下敷きにした画像が操作を吸わないように (§9)。
    let path = dir.file("inside.png", png(64, 64));
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":image {}<CR>", path.display()));

    editor.cursor = Point::new(112.0, 112.0);
    feed(&mut editor, "x");
    assert!(has_error(&editor));
    assert_eq!(image_count(&editor), 1);
}

#[test]
fn 画像を回すと向きごと回る() {
    let dir = TempDir::new();
    let path = dir.file("rotate.png", png(32, 24));
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":image {}<CR>", path.display()));

    // 左上を支点に時計回りに 90°。右下 (+32, +24) は (-24, +32) へ移る。
    feed(&mut editor, "r90l<CR>");
    let (anchor, end) = first_leaf(&editor);
    assert!(close(anchor, Point::new(80.0, 80.0)), "{anchor:?}");
    assert!(close(end, Point::new(56.0, 112.0)), "{end:?}");
}

#[test]
fn 画像を拡大すると縦横とも伸びる() {
    let dir = TempDir::new();
    let path = dir.file("scale.png", png(32, 24));
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":image {}<CR>", path.display()));

    feed(&mut editor, ":scale 200%<CR>");
    let bounds = editor.document.leaves().next().unwrap().bounding_box();
    assert!((bounds.width() - 64.0).abs() < 1e-6, "{bounds:?}");
    assert!((bounds.height() - 48.0).abs() < 1e-6, "{bounds:?}");
}

#[test]
fn 画像はwとeとyとpで他の図形と同じに扱える() {
    let dir = TempDir::new();
    let path = dir.file("motions.png", png(32, 24));
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":image {}<CR>", path.display()));

    editor.cursor = Point::new(0.0, 0.0);
    feed(&mut editor, "w");
    assert_eq!(editor.cursor, Point::new(80.0, 80.0));
    feed(&mut editor, "e");
    assert_eq!(editor.cursor, Point::new(112.0, 104.0));

    feed(&mut editor, "yy");
    editor.cursor = Point::new(200.0, 200.0);
    feed(&mut editor, "p");
    assert_eq!(image_count(&editor), 2);
}

#[test]
fn 画像を書き出して開き直しても同じ画像が戻る() {
    let dir = TempDir::new();
    let png = dir.file("roundtrip.png", png(32, 24));
    let svg = dir.join("image.svg");
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":image {}<CR>", png.display()));
    feed(&mut editor, "r90l<CR>");
    feed(&mut editor, &format!(":w {}<CR>", svg.display()));
    let before = editor.document.objects().next().unwrap().shape.clone();

    feed(&mut editor, ":enew!<CR>");
    assert_eq!(editor.document.leaf_count(), 0);
    feed(&mut editor, &format!(":e {}<CR>", svg.display()));

    let after = editor.document.objects().next().unwrap().shape.clone();
    let (Shape::Image(before), Shape::Image(after)) = (before, after) else {
        panic!("画像のまま戻るはず");
    };
    assert_eq!(before.data, after.data);
    for (a, b) in before
        .affine
        .as_coeffs()
        .iter()
        .zip(after.affine.as_coeffs())
    {
        assert!((a - b).abs() < 1e-6);
    }
}

fn background_bounds(editor: &Editor) -> kurbo::Rect {
    editor
        .document
        .background
        .as_ref()
        .expect("下敷きがある")
        .bounding_box()
}

#[test]
fn backgroundは縦横比を保ってキャンバスに収め中央に敷く() {
    let dir = TempDir::new();
    // 40x20 を 800x600 に収めると 20 倍の 800x400。上下に 100 ずつ空く。
    let path = dir.file("background-fit.png", png(40, 20));
    let mut editor = editor_at(80.0, 80.0);
    assert_eq!(editor.document.canvas, kurbo::Size::new(800.0, 600.0));
    feed(&mut editor, &format!(":background {}<CR>", path.display()));

    let message = editor.message().expect("知らせが出る");
    assert!(!message.is_error, "{}", message.text);
    assert!(message.text.contains("40x20"), "{}", message.text);
    let bounds = background_bounds(&editor);
    for (got, want) in [
        (bounds.x0, 0.0),
        (bounds.y0, 100.0),
        (bounds.x1, 800.0),
        (bounds.y1, 500.0),
    ] {
        assert!((got - want).abs() < 1e-6, "{bounds:?}");
    }
    assert_eq!(editor.document.leaf_count(), 0, "下敷きは木に入らない");
    assert!(editor.is_modified());

    feed(&mut editor, ":background<CR>");
    assert!(
        editor
            .message()
            .is_some_and(|m| m.text == "background: 40x20")
    );

    feed(&mut editor, "u");
    assert!(editor.document.background.is_none());
    assert!(!editor.is_modified());
}

#[test]
fn 下敷きはモーションでも操作でも掴まない() {
    let dir = TempDir::new();
    let path = dir.file("background-ignored.png", png(40, 20));
    let mut editor = editor_at(400.0, 300.0);
    feed(&mut editor, &format!(":background {}<CR>", path.display()));

    // 縁の上 (左端) に立っても x は当たらない。
    editor.cursor = Point::new(0.0, 300.0);
    feed(&mut editor, "x");
    assert!(has_error(&editor));
    editor.cursor = Point::new(400.0, 300.0);
    feed(&mut editor, "w");
    assert_eq!(
        editor.cursor,
        Point::new(400.0, 300.0),
        "w の行き先にならない"
    );
    assert!(editor.document.background.is_some());
}

#[test]
fn backgroundは差し替えられnobackgroundで外しuで戻る() {
    let dir = TempDir::new();
    let wide = dir.file("background-wide.png", png(40, 20));
    let tall = dir.file("background-tall.png", png(20, 40));
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":background {}<CR>", wide.display()));
    feed(&mut editor, &format!(":background {}<CR>", tall.display()));
    // 20x40 は 15 倍の 300x600 で、左右に 250 ずつ空く。
    assert!((background_bounds(&editor).x0 - 250.0).abs() < 1e-6);

    feed(&mut editor, ":nobackground<CR>");
    assert!(editor.document.background.is_none());
    feed(&mut editor, "u");
    assert!((background_bounds(&editor).x0 - 250.0).abs() < 1e-6);
    feed(&mut editor, "u");
    assert!(
        (background_bounds(&editor).y0 - 100.0).abs() < 1e-6,
        "前の下敷きに戻る"
    );
}

#[test]
fn 下敷きが無いときと読めないときはエラーで何も変えない() {
    let mut editor = editor_at(80.0, 80.0);
    for command in [
        ":background<CR>",
        ":nobackground<CR>",
        ":background /nonexistent/vink.png<CR>",
    ] {
        feed(&mut editor, command);
        assert!(has_error(&editor), "{command}");
    }
    assert!(editor.document.background.is_none());
    assert!(!editor.is_modified());
}

#[test]
fn 下敷きを書き出して開き直しても同じ下敷きが戻りenewで消える() {
    let dir = TempDir::new();
    let png = dir.file("background-roundtrip.png", png(40, 20));
    let svg = dir.join("background.svg");
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":background {}<CR>", png.display()));
    feed(&mut editor, &format!(":w {}<CR>", svg.display()));
    let before = editor.document.background.clone().unwrap();

    feed(&mut editor, ":enew!<CR>");
    assert!(editor.document.background.is_none());
    feed(&mut editor, &format!(":e {}<CR>", svg.display()));

    let after = editor
        .document
        .background
        .clone()
        .expect("下敷きとして戻る");
    assert_eq!(before.data, after.data);
    for (a, b) in before
        .affine
        .as_coeffs()
        .iter()
        .zip(after.affine.as_coeffs())
    {
        assert!((a - b).abs() < 1e-6);
    }
    assert_eq!(editor.document.leaf_count(), 0, "図形として読まない");
}

#[test]
fn 下敷きの表示を切り替えても下敷きは残る() {
    let dir = TempDir::new();
    let path = dir.file("background-visible.png", png(40, 20));
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, &format!(":background {}<CR>", path.display()));
    assert!(editor.show_background, "既定は表示する");

    feed(&mut editor, ":set nobackgroundvisible<CR>");
    assert!(!editor.show_background);
    assert!(editor.document.background.is_some(), "隠しても消さない");
    feed(&mut editor, ":set backgroundvisible!<CR>");
    assert!(editor.show_background);
    feed(&mut editor, ":set backgroundvisible!<CR>");
    assert!(!editor.show_background);
    feed(&mut editor, ":set backgroundvisible<CR>");
    assert!(editor.show_background);

    // 見え方の設定なので、履歴にも未保存にも乗らない。
    feed(&mut editor, "u");
    assert!(editor.document.background.is_none());
    assert!(!editor.is_modified());
}

#[test]
fn 下敷きの濃さを0から1まで変えられる() {
    let mut editor = Editor::default();
    assert_eq!(editor.background_opacity, 0.5);
    feed(&mut editor, ":set backgroundopacity=0.25<CR>");
    assert_eq!(editor.background_opacity, 0.25);
    feed(&mut editor, ":set backgroundopacity=1<CR>");
    assert_eq!(editor.background_opacity, 1.0);
    feed(&mut editor, ":set backgroundopacity=0<CR>");
    assert_eq!(editor.background_opacity, 0.0);
    for bad in ["1.5", "-0.1", "abc", "NaN", ""] {
        feed(&mut editor, &format!(":set backgroundopacity={bad}<CR>"));
        assert!(has_error(&editor), "{bad:?} はエラー");
        assert_eq!(editor.background_opacity, 0.0, "{bad:?} は値を変えない");
    }
    assert!(!editor.is_modified(), ":set は履歴に積まない");
}
