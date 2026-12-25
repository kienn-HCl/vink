//! ビュー (§4.1 の `zz` `zi` `zo`、`H` `M` `L`) とマウスのパン・ズーム (§6)。

use super::*;

/// キャンバス全体がちょうど見えている状態から始める。
fn editor_with_view() -> Editor {
    let mut editor = Editor::default();
    editor.set_view_area(DEFAULT_CANVAS, 1.0);
    editor
}

/// その点が見えているか。可視範囲は閉区間として見る (端はまだ見えている)。
fn shows(editor: &Editor, p: Point) -> bool {
    let visible = editor.view.visible();
    (visible.x0..=visible.x1).contains(&p.x) && (visible.y0..=visible.y1).contains(&p.y)
}

#[test]
fn 等倍ではhmlがキャンバスの上端中央下端へ行く() {
    let mut editor = editor_with_view();
    feed(&mut editor, "H");
    assert_eq!(editor.cursor().y, 0.0);
    feed(&mut editor, "L");
    assert_eq!(editor.cursor().y, DEFAULT_CANVAS.height);
    // 中央は交点に載るまで丸められる。
    feed(&mut editor, "M");
    assert!((editor.cursor().y - DEFAULT_CANVAS.height / 2.0).abs() <= DEFAULT_GRID / 2.0);
}

#[test]
fn hmlはx座標を保つ() {
    let mut editor = editor_with_view();
    feed(&mut editor, "0 8l");
    let x = editor.cursor().x;
    for keys in ["H", "M", "L"] {
        feed(&mut editor, keys);
        assert_eq!(editor.cursor().x, x, "{keys} が x を動かした");
    }
}

#[test]
fn 拡大するとhとlは見えている範囲の端へ行く() {
    let mut editor = editor_with_view();
    feed(&mut editor, "zz8zi");
    let visible = editor.view.visible();
    assert!(
        visible.height() < DEFAULT_CANVAS.height,
        "拡大できていない ({visible:?})"
    );
    feed(&mut editor, "H");
    let top = editor.cursor().y;
    assert!(top > 0.0, "キャンバスの上端まで行ってしまった");
    assert!(
        (top - visible.y0).abs() <= DEFAULT_GRID,
        "見えている上端から離れている ({top} vs {visible:?})"
    );
}

#[test]
fn ziとzoは倍率を1段ずつ変えカウントで段数を取る() {
    let mut editor = editor_with_view();
    feed(&mut editor, "zi");
    assert!((editor.view.zoom() - 1.25).abs() < 1e-9);
    feed(&mut editor, "zo");
    assert!((editor.view.zoom() - 1.0).abs() < 1e-9);
    feed(&mut editor, "3zi");
    assert!((editor.view.zoom() - 1.25_f64.powi(3)).abs() < 1e-9);
}

#[test]
fn zzはカーソルを表示の中央へ持ってくる() {
    let mut editor = editor_with_view();
    feed(&mut editor, "8zi");
    feed(&mut editor, "0gg20l20j");
    feed(&mut editor, "zz");
    let center = editor.view.visible().center();
    let cursor = editor.cursor();
    assert!(
        (center - cursor).hypot() < 1e-6,
        "中央に来ていない ({center:?} vs {cursor:?})"
    );
}

#[test]
fn 拡大中に動くと表示がカーソルを追う() {
    let mut editor = editor_with_view();
    feed(&mut editor, "0gg8zi");
    // 右へ抜けていく。ビューが追わなければ画面外に出る。
    for _ in 0..40 {
        feed(&mut editor, "5l");
        assert!(
            shows(&editor, editor.cursor()),
            "カーソルが画面外に出た ({:?} vs {:?})",
            editor.cursor(),
            editor.view.visible()
        );
    }
}

#[test]
fn 等倍ではg0とgダラーがキャンバスの左端右端へ行く() {
    let mut editor = editor_with_view();
    feed(&mut editor, "g0");
    assert_eq!(editor.cursor().x, 0.0);
    feed(&mut editor, "g$");
    assert_eq!(editor.cursor().x, DEFAULT_CANVAS.width);
    // 中央は交点に載るまで丸められる。
    feed(&mut editor, "gm");
    assert!((editor.cursor().x - DEFAULT_CANVAS.width / 2.0).abs() <= DEFAULT_GRID / 2.0);
}

#[test]
fn g0とgダラーはy座標を保つ() {
    let mut editor = editor_with_view();
    feed(&mut editor, "gg8j");
    let y = editor.cursor().y;
    for keys in ["g0", "gm", "g$"] {
        feed(&mut editor, keys);
        assert_eq!(editor.cursor().y, y, "{keys} が y を動かした");
    }
}

#[test]
fn 拡大するとg0とgmは見えている範囲で決まる() {
    let mut editor = editor_with_view();
    feed(&mut editor, "zz8zi");
    let visible = editor.view.visible();
    assert!(visible.width() < DEFAULT_CANVAS.width, "拡大できていない");
    feed(&mut editor, "g0");
    let left = editor.cursor().x;
    assert!(left > 0.0, "キャンバスの左端まで行ってしまった");
    assert!(
        (left - visible.x0).abs() <= DEFAULT_GRID,
        "見えている左端から離れている ({left} vs {visible:?})"
    );
    feed(&mut editor, "gm");
    let middle = editor.cursor().x;
    assert!(
        (middle - visible.center().x).abs() <= DEFAULT_GRID,
        "見えている中央から離れている ({middle} vs {visible:?})"
    );
}

#[test]
fn 縮小しきってもキャンバス全体が見えたままになる() {
    let mut editor = editor_with_view();
    feed(&mut editor, "20zo");
    let visible = editor.view.visible();
    assert!(
        visible.contains(Point::ZERO)
            && visible.contains(Point::new(DEFAULT_CANVAS.width, DEFAULT_CANVAS.height)),
        "キャンバスが収まっていない ({visible:?})"
    );
    // 縮小しても中央はキャンバスの中央のまま。外の余白へは寄らない。
    assert_eq!(
        visible.center(),
        Point::new(DEFAULT_CANVAS.width / 2.0, DEFAULT_CANVAS.height / 2.0)
    );
}

/// (96, 96) から右へ2グリッドの線を1本描き、カーソルを始点へ置く。
fn line_at_96(editor: &mut Editor) {
    editor.cursor = Point::new(96.0, 96.0);
    feed(editor, "i2l<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
}

/// 拡大して、カーソルが画面の外に出るまでパンした状態。
fn panned_away() -> Editor {
    let mut editor = editor_with_view();
    line_at_96(&mut editor);
    feed(&mut editor, "8zi");
    assert!(editor.pan_by(Vec2::new(-1200.0, -1200.0)));
    assert!(!shows(&editor, editor.cursor()), "カーソルがまだ見えている");
    editor
}

#[test]
fn パンはカーソルも選択も未保存の状態も変えない() {
    let mut editor = editor_with_view();
    line_at_96(&mut editor);
    feed(&mut editor, "v");
    assert_eq!(editor.selection().len(), 1);
    feed(&mut editor, "4zi");

    let cursor = editor.cursor();
    let selection = editor.selection().to_vec();
    let modified = editor.is_modified();
    let leaves = editor.document.leaf_count();
    assert!(modified, "描いたので未保存");

    assert!(editor.pan_by(Vec2::new(24.0, 16.0)));
    assert_eq!(editor.cursor(), cursor);
    assert_eq!(editor.selection(), selection.as_slice());
    assert_eq!(editor.is_modified(), modified);
    assert_eq!(editor.document.leaf_count(), leaves);

    let before = editor.view;
    assert!(editor.zoom_at(1, Point::new(200.0, 150.0)));
    assert_ne!(editor.view, before);
    assert_eq!(editor.cursor(), cursor);
    assert_eq!(editor.selection(), selection.as_slice());
    assert_eq!(editor.is_modified(), modified);
}

#[test]
fn 拡大してパンしたあとfを押しても画面は戻らずラベルを選ぶと戻る() {
    let mut editor = editor_with_view();
    line_at_96(&mut editor);
    // 2本目はカーソルから離れた所へ置く。パンした画面の端の近くに来る。
    editor.cursor = Point::new(408.0, 376.0);
    feed(&mut editor, "i2l<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "8zi");
    assert!(editor.pan_by(Vec2::new(-1200.0, -1200.0)));
    assert!(!shows(&editor, editor.cursor()));

    let before = editor.view;
    feed(&mut editor, "f");
    assert!(editor.hints().is_some());
    assert_eq!(editor.view, before, "ヒント待ちのあいだは戻さない");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));

    let second = editor.hints().unwrap().hints[1].label.clone();
    feed(&mut editor, &second);
    assert!(editor.hints().is_none());
    assert_eq!(editor.cursor(), Point::new(408.0, 376.0));
    assert_ne!(editor.view, before);
    assert!(shows(&editor, editor.cursor()), "ラベルを選んだら見える");
}

#[test]
fn キー列の途中では画面を戻さず操作が終わると戻る() {
    let mut editor = panned_away();
    let before = editor.view;
    feed(&mut editor, "3");
    assert_eq!(editor.view, before, "キー列の途中では戻さない");
    assert!(!shows(&editor, editor.cursor()));

    feed(&mut editor, "l");
    assert_ne!(editor.view, before);
    assert!(shows(&editor, editor.cursor()));
}

#[test]
fn レジスタ名待ちでも画面を戻さず取り終えると戻る() {
    let mut editor = panned_away();
    let before = editor.view;
    feed(&mut editor, "q");
    assert_eq!(editor.view, before, "レジスタ名を待つあいだは戻さない");
    feed(&mut editor, "a");
    assert!(shows(&editor, editor.cursor()));
}

#[test]
fn 注目点ヒントはラベルを出す前にカーソルへ戻す() {
    let mut editor = editor_with_view();
    line_at_96(&mut editor);
    feed(&mut editor, "8zi");
    assert!(editor.pan_by(Vec2::new(-1200.0, -1200.0)));
    assert!(!shows(&editor, editor.cursor()));

    let before = editor.view;
    feed(&mut editor, "F");
    assert!(editor.hints().is_some());
    assert_ne!(editor.view, before, "F は出す前に戻す");
    assert!(shows(&editor, editor.cursor()));
}

#[test]
fn 点の編集のラベルも出す前にカーソルへ戻す() {
    let mut editor = editor_with_view();
    line_at_96(&mut editor);
    feed(&mut editor, "8zi");
    assert!(editor.pan_by(Vec2::new(-1200.0, -1200.0)));
    assert!(!shows(&editor, editor.cursor()));

    let before = editor.view;
    feed(&mut editor, "B");
    assert_eq!(editor.mode(), Mode::Points);
    assert!(editor.hints().is_some());
    assert_ne!(editor.view, before, "B は出す前に戻す");
    assert!(shows(&editor, editor.cursor()));
}

#[test]
fn ポップアップ中はマウスで動かさない() {
    let mut editor = editor_with_view();
    line_at_96(&mut editor);
    feed(&mut editor, "4zi");
    feed(&mut editor, ":fill<CR>");
    assert!(editor.popup().is_some());

    let before = editor.view;
    assert!(!editor.pan_by(Vec2::new(24.0, 16.0)));
    assert!(!editor.zoom_at(1, Point::new(200.0, 150.0)));
    assert_eq!(editor.view, before);
}

#[test]
fn マウスのズームは画面上の点を固定する() {
    let mut editor = editor_with_view();
    feed(&mut editor, "4zi");
    let screen = Point::new(240.0, 180.0);
    let focus = editor.view.to_canvas(screen);
    let before = editor.view.to_screen(focus);

    assert!(editor.zoom_at(1, screen));
    assert!((editor.view.zoom() - 1.25_f64.powi(5)).abs() < 1e-9);
    let after = editor.view.to_screen(focus);
    assert!((after - before).hypot() <= 1.0, "{before:?} -> {after:?}");
}

#[test]
fn キャンバスの外を指すズームはキャンバスの中へ収める() {
    let mut editor = editor_with_view();
    feed(&mut editor, "4zi");
    for screen in [Point::new(-600.0, -600.0), Point::new(2000.0, 2000.0)] {
        let focus = editor.view.to_canvas(screen);
        let inside = Point::new(
            focus.x.clamp(0.0, DEFAULT_CANVAS.width),
            focus.y.clamp(0.0, DEFAULT_CANVAS.height),
        );
        let before = editor.view.to_screen(inside);
        assert!(editor.zoom_at(1, screen));
        let after = editor.view.to_screen(inside);
        assert!(
            (after - before).hypot() <= 1.0,
            "{screen:?}: {before:?} -> {after:?}"
        );
    }
}

#[test]
fn マウスの操作はマクロの録画に入らない() {
    let mut editor = editor_with_view();
    line_at_96(&mut editor);
    feed(&mut editor, "4zi");
    feed(&mut editor, "qa");
    assert!(editor.recording_register().is_some());

    editor.pan_by(Vec2::new(24.0, 16.0));
    editor.zoom_at(1, Point::new(200.0, 150.0));
    feed(&mut editor, "q");
    assert!(editor.macros.registers[&'a'].is_empty());
}
