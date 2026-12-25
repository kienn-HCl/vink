//! オブジェクトへ飛ぶモーション `w` `b` `e` (§4.1) と、着地した先で操作が効くこと。

use super::*;

#[test]
fn グリッドを広げてもwの着地点で掴める() {
    // 許容半径を既定値で固定していた頃は、`:set gridwidth=32` のあと `w` で飛んだ先が
    // 対象から 16px 離れ、`x` が黙って空振りしていた。
    for width in [8.0_f64, 16.0, 32.0, 64.0] {
        let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(80.0, 80.0, 160.0, 160.0))]);
        editor.cursor = Point::new(8.0, 8.0);
        feed(&mut editor, &format!(":set gridwidth={width}<CR>w"));
        feed(&mut editor, "x");
        assert_eq!(
            editor.document.leaf_count(),
            0,
            "grid={width} で w の着地点から x が効かない"
        );
    }
}

#[test]
fn wで飛んだ図形の上でそのまま編集できる() {
    // 代表点が輪郭から離れていると、着地した先で `x` が空振りする。
    // 楕円の中心を代表点にしていた頃に実際に起きた (§9)。
    let shapes = vec![
        Shape::rect(Rect::new(400.0, 304.0, 464.0, 344.0)),
        Shape::Ellipse(Ellipse::new(
            Point::new(544.0, 344.0),
            Vec2::new(48.0, 32.0),
            0.0,
        )),
    ];
    for index in 0..shapes.len() {
        let mut editor = editor_with_shapes(shapes.clone());
        editor.cursor = Point::new(8.0, 8.0);
        feed(&mut editor, &"w".repeat(index + 1));
        feed(&mut editor, "x");
        assert_eq!(
            editor.document.leaf_count(),
            shapes.len() - 1,
            "{}番目の図形へ w で飛んだ先で x が効かない",
            index
        );
    }
}

#[test]
fn 図形の代表点は輪郭の上にある() {
    for shape in [
        Shape::rect(Rect::new(400.0, 304.0, 464.0, 344.0)),
        Shape::Ellipse(Ellipse::new(
            Point::new(544.0, 344.0),
            Vec2::new(48.0, 32.0),
            0.0,
        )),
    ] {
        let editor = editor_with_shapes(vec![shape]);
        let object = editor.document.nth_leaf(0).unwrap();
        assert!(
            object.distance_to(object.anchor()) <= editor.hit_radius(),
            "代表点 {:?} が輪郭から離れている",
            object.anchor()
        );
    }
}

#[test]
fn wで次のオブジェクトの代表点へ飛ぶ() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);
    assert_eq!(
        anchors(&editor),
        vec![Point::new(96.0, 96.0), Point::new(296.0, 200.0)]
    );

    // どのオブジェクトにも乗っていない位置からは先頭へ
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "w");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
    // 乗っている状態からは次へ
    feed(&mut editor, "w");
    assert_eq!(editor.cursor(), Point::new(296.0, 200.0));
    // 末尾では止まる
    feed(&mut editor, "w");
    assert_eq!(editor.cursor(), Point::new(296.0, 200.0));
}

#[test]
fn bで前のオブジェクトへ戻る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);

    // 描き終わったカーソルは2本目の線の上にある
    feed(&mut editor, "b");
    assert_eq!(
        editor.cursor(),
        Point::new(96.0, 96.0),
        "乗っている線の1つ前へ"
    );
    feed(&mut editor, "b");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0), "先頭で止まる");

    // どこにも乗っていない位置からは末尾へ
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "b");
    assert_eq!(editor.cursor(), Point::new(296.0, 200.0));
}

#[test]
fn wはカウントで飛ばせる() {
    let mut editor = Editor::default();
    for i in 0..3 {
        draw_line(&mut editor, 96.0 + f64::from(i) * 200.0, 96.0);
    }
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "3w");
    assert_eq!(editor.cursor(), Point::new(496.0, 96.0));
}

#[test]
fn オブジェクトが無ければwは動かない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "w");
    assert_eq!(editor.cursor(), Point::new(80.0, 80.0));
}

/// `draw_line(x, y)` で描いた線の末尾。右へ 2グリッドの終点。
fn end_of(x: f64, y: f64) -> Point {
    Point::new(x + 2.0 * DEFAULT_GRID, y)
}

#[test]
fn eで乗っているオブジェクトの末尾へ飛ぶ() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);

    // 始点に乗っていれば、そのオブジェクトの末尾へ
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), end_of(96.0, 96.0));
    // 末尾にいれば、次のオブジェクトの末尾へ
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), end_of(296.0, 200.0));
    // 最後のオブジェクトの末尾では止まる
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), end_of(296.0, 200.0));
}

#[test]
fn どこにも乗っていなければeは先頭のオブジェクトの末尾へ() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), end_of(96.0, 96.0));
}

#[test]
fn eはカウントで飛ばせる() {
    let mut editor = Editor::default();
    for i in 0..3 {
        draw_line(&mut editor, 96.0 + f64::from(i) * 200.0, 96.0);
    }
    // 始点から 2e: 1回目で自分の末尾、2回目で次の末尾 (vim の 2e と同じ)
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "2e");
    assert_eq!(editor.cursor(), end_of(296.0, 96.0));
    // 乗っていない位置からの 3e は3つ目の末尾
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "3e");
    assert_eq!(editor.cursor(), end_of(496.0, 96.0));
}

#[test]
fn 繋いで描いた線はeで順に辿れる() {
    // 前の線の末尾は次の線の始点でもある。そこでは次の線に乗っているとみなす (§9)。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space><CR>2j<Space><Esc>");
    assert_eq!(editor.document.leaf_count(), 2);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), Point::new(112.0, 96.0));
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), Point::new(112.0, 112.0));
}

#[test]
fn オブジェクトが無ければeは動かない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), Point::new(80.0, 80.0));
}

#[test]
fn wとeで矩形と楕円の両端を行き来する() {
    let mut editor = editor_with_shapes(vec![
        Shape::rect(Rect::new(80.0, 80.0, 160.0, 120.0)),
        Shape::Ellipse(Ellipse::new(
            Point::new(400.0, 304.0),
            Vec2::new(48.0, 32.0),
            0.0,
        )),
    ]);
    editor.cursor = Point::new(8.0, 400.0);
    feed(&mut editor, "w");
    assert_eq!(editor.cursor(), Point::new(80.0, 80.0), "矩形の代表点");
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), Point::new(160.0, 120.0), "対角の角");
    feed(&mut editor, "w");
    assert_eq!(editor.cursor(), Point::new(448.0, 304.0), "楕円の右端");
    feed(&mut editor, "e");
    assert_eq!(editor.cursor(), Point::new(352.0, 304.0), "楕円の左端");
    // 末尾の上でもその図形を掴める
    feed(&mut editor, "x");
    assert_eq!(editor.document.leaf_count(), 1);
}

#[test]
fn eはジャンプリストに積む() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "e<C-o>");
    assert_eq!(editor.cursor(), Point::new(0.0, 400.0));
}

#[test]
fn 作図中のeで既存の線の末尾へ繋ぐ() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 200.0);
    feed(&mut editor, "ie<Space><Esc>");
    assert_eq!(editor.document.leaf_count(), 2);
    let last = editor.document.nth_leaf(1).unwrap();
    assert_eq!(last.end_point(), end_of(96.0, 96.0));
}

#[test]
fn 凹形状でも代表点は図形の上にある() {
    // コの字 (右へ→下へ→左へ)。バウンディングボックス中心は空白部分に落ちるが、
    // 始点なら図形の上にあるので、飛んだ先でそのまま操作できる。
    let mut editor = editor_at(200.0, 200.0);
    feed(&mut editor, "i8l<Space>8j<Space>8h<Space><Esc>");

    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "w");
    assert_eq!(editor.cursor(), Point::new(200.0, 200.0));
    assert_eq!(z_under_cursor(&editor), Some(0), "飛び先が図形の上にある");

    feed(&mut editor, "dd");
    assert_eq!(editor.document.leaf_count(), 0, "飛んだ先で削除できる");
}

/// 変形で代表点を格子から外した図形を1つ置く。
fn editor_with_offgrid_object() -> Editor {
    let mut editor = Editor::default();
    let mut path = BezPath::new();
    path.move_to(Point::new(96.0, 96.0));
    path.line_to(Point::new(160.0, 96.0));
    let object = editor
        .document
        .new_object(Shape::Path(path), Style::default());
    let mut layer = editor.document.new_layer("layer0");
    layer.push(object);
    editor.document.replace_layers(vec![layer]);
    // 中心まわりに回すと、始点が交点から外れる。
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "R30l<Esc>");
    editor.cursor = Point::new(8.0, 8.0);
    editor
}

#[test]
fn wは代表点そのものに着地する() {
    let mut editor = editor_with_offgrid_object();
    let anchor = editor.document.nth_leaf(0).unwrap().anchor();
    assert!(
        (anchor.x % DEFAULT_GRID).abs() > 1e-6,
        "前提: 代表点が格子から外れている ({anchor:?})"
    );
    feed(&mut editor, "w");
    assert!(
        (editor.cursor() - anchor).hypot() < 1e-9,
        "着地 {:?} が代表点 {anchor:?} と一致しない",
        editor.cursor()
    );
}

#[test]
fn 着地した先で編集が空振りしない() {
    let mut editor = editor_with_offgrid_object();
    feed(&mut editor, "wx");
    assert_eq!(editor.document.leaf_count(), 0, "x が効く");
}

#[test]
fn 次のhjklで格子へ戻る() {
    let mut editor = editor_with_offgrid_object();
    feed(&mut editor, "wl");
    let c = editor.cursor();
    assert!(
        (c.x % DEFAULT_GRID).abs() < 1e-9 && (c.y % DEFAULT_GRID).abs() < 1e-9,
        "hjkl のあとは交点に載る ({c:?})"
    );
}

#[test]
fn 位置モーションは格子の交点に載る() {
    let mut editor = editor_at(8.0, 8.0);
    for keys in [
        "3l", "2j", "gg", "G", "0", "$", "H", "M", "L", "g0", "gm", "g$",
    ] {
        feed(&mut editor, keys);
        let c = editor.cursor();
        assert!(
            (c.x % DEFAULT_GRID).abs() < 1e-9 && (c.y % DEFAULT_GRID).abs() < 1e-9,
            "{keys} のあとが交点でない ({c:?})"
        );
    }
}
