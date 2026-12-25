//! 変形 (§4.1 の `m` `s` `r` `S` `R`、§4.4 の `:move` など) と反転 (§9 の「鏡映では降格しない」)。

use super::*;

#[test]
fn mで掴んで動かしenterで確定する() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "m"); // 暗黙の対象 (カーソル直下) を掴む
    feed(&mut editor, "5l2j");
    // 掴んでいる間はカーソルも一緒に動く
    assert_eq!(editor.cursor(), Point::new(136.0, 112.0));
    feed(&mut editor, "<CR>");
    assert_eq!(anchors(&editor), vec![Point::new(136.0, 112.0)]);
}

#[test]
fn 変形動詞は目的語を待たずに始まる() {
    // s の直後にそのまま量を指定できる。オペレータだった頃は `+` が
    // 目的語として解釈されて破棄されていた (§9)。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // 幅16
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "s10+");
    assert!(
        editor.transform_label().is_some(),
        "押した時点で変形が始まる"
    );
    feed(&mut editor, "<CR>");

    let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
    assert!((bounds.x1 - bounds.x0 - 17.6).abs() < 1e-6, "+10%");
}

#[test]
fn 回転も直接量を指定できる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "r90l<CR>");

    let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
    assert!((bounds.y1 - 112.0).abs() < 1e-6, "始点を支点に真下へ倒れる");
}

#[test]
fn 対象がなければ変形はエラーになる() {
    let mut editor = editor_at(400.0, 400.0);
    feed(&mut editor, "s");
    assert!(editor.transform_label().is_none());
    assert!(has_error(&editor));
}

#[test]
fn ビジュアルで選んでから変形できる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);

    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v8j");
    assert_eq!(editor.selection().len(), 2);

    feed(&mut editor, "m4l<CR>");
    assert_eq!(editor.mode(), Mode::Normal);
    assert_eq!(anchors(&editor)[0], Point::new(128.0, 96.0));
    assert_eq!(anchors(&editor)[1], Point::new(128.0, 160.0));
}

#[test]
fn vの軌跡が記録され抜けると消える() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v");
    assert_eq!(editor.visual_trail(), [Point::new(96.0, 96.0)]);
    feed(&mut editor, "4l2j");
    assert_eq!(
        editor.visual_trail(),
        [
            Point::new(96.0, 96.0),
            Point::new(128.0, 96.0),
            Point::new(128.0, 112.0)
        ]
    );

    feed(&mut editor, "<Esc>");
    assert!(editor.visual_trail().is_empty());
}

#[test]
fn 矩形選択では軌跡を描かない() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "<C-v>4l2j");
    assert!(
        editor.visual_trail().is_empty(),
        "矩形そのものが見えるので不要"
    );
    assert!(editor.visual_rect().is_some());
}

#[test]
fn 変形はescで確定する() {
    // 量を調整したあとはほぼ必ず残したいので、確定に余分な打鍵を要求しない。
    // ドローモードの ESC が「確定してノーマルへ」であるのとも揃う (§9)。
    for confirm in ["<Esc>", "<CR>"] {
        let mut editor = Editor::default();
        draw_line(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, &format!("m5l2j{confirm}"));
        assert_eq!(
            anchors(&editor),
            vec![Point::new(136.0, 112.0)],
            "{confirm} で確定するはず"
        );
        assert_eq!(editor.cursor(), Point::new(136.0, 112.0), "カーソルも動く");
    }
}

#[test]
fn 確定した変形はuで戻せる() {
    // ESC が確定になったぶん、取り消しは undo が引き受ける。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "m5l2j<Esc>u");
    assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)], "形は元通り");
}

#[test]
fn 変形中は他の編集を受け付けない() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "s50+");

    // undo は履歴とプレビューを食い違わせるので通さない
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 2);
    assert!(has_error(&editor));

    // 削除も通さない
    feed(&mut editor, "x");
    assert_eq!(editor.document.leaf_count(), 2);

    // 別の変形動詞で上書きされない
    feed(&mut editor, "r");
    assert_eq!(
        editor.transform_label().as_deref(),
        Some("SCALE 150%, 150%")
    );

    // 量の指定と確定は通る
    feed(&mut editor, "50+<CR>");
    assert!(editor.transform_label().is_none());
    let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
    assert!(
        (bounds.x1 - bounds.x0 - 32.0).abs() < 1e-6,
        "+100% で幅が倍"
    );
}

#[test]
fn 変形中に削除してもオブジェクトが失われない() {
    // 以前は x でプレビュー中のオブジェクトが消え、ESC でも戻らなかった。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "s50+x<Esc>");
    assert_eq!(editor.document.leaf_count(), 1);
    assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)], "形も元通り");
}

#[test]
fn 変形はundoで戻せる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "m5l<CR>");
    assert_eq!(anchors(&editor), vec![Point::new(136.0, 96.0)]);

    feed(&mut editor, "u");
    assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)]);
}

#[test]
fn 小文字rはカーソルを支点に回す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
    // 始点にカーソルを置いて 90度回すと、線は下向きになる
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "r90l<CR>");

    let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
    assert!((bounds.x1 - 96.0).abs() < 1e-6, "支点の x に畳まれる");
    assert!((bounds.y1 - 112.0).abs() < 1e-6, "下へ伸びる");
}

#[test]
fn 大文字rは対象の中心を支点に回す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // 中心は (104,96)
    // カーソルを遠くに置いても、支点は対象の中心
    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "w"); // 選択のためカーソルを載せる
    feed(&mut editor, "R180l<CR>");

    // 180度回しても中心対称なので、位置は変わらない
    let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
    assert!((bounds.x0 - 96.0).abs() < 1e-6);
    assert!((bounds.x1 - 112.0).abs() < 1e-6);
}

#[test]
fn プラスとマイナスで縦横まとめて拡大縮小する() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // 幅16
    editor.cursor = Point::new(96.0, 96.0);
    // 支点が始点なので、100% 増やすと幅が倍になる
    feed(&mut editor, "s100+<CR>");

    let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
    assert!((bounds.x1 - bounds.x0 - 32.0).abs() < 1e-6, "幅が倍");
}

/// パスの頂点がすべて有限か。
fn all_finite(object: &Object) -> bool {
    let b = object.bounding_box();
    [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite())
}

#[test]
fn 倍率は0を飛ばして負へ進む() {
    // ちょうど 0 には止まらず、+1% の次は -1%。0 で図形が潰れないようにする (§9)。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "S99h");
    assert_eq!(editor.transform_label().as_deref(), Some("SCALE 1%, 100%"));
    feed(&mut editor, "h");
    assert_eq!(editor.transform_label().as_deref(), Some("SCALE -1%, 100%"));
    feed(&mut editor, "l");
    assert_eq!(editor.transform_label().as_deref(), Some("SCALE 1%, 100%"));
    // 一度に跨いでも 0 のぶん1押し余分に進む: 1 - 300 = -299 → -300、100 - 300 → -201
    feed(&mut editor, "300-");
    assert_eq!(
        editor.transform_label().as_deref(),
        Some("SCALE -300%, -201%")
    );
    feed(&mut editor, "<Esc>");
    let object = editor.document.nth_leaf(0).unwrap();
    assert!(all_finite(object));
    assert!(object.bounding_box().width() > 0.0, "潰れていない");
}

/// 角の集合が一致するか (並び順は問わない)。
fn same_corners(a: RotatedRect, b: RotatedRect) -> bool {
    let key = |p: &Point| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
    let (mut a, mut b) = (a.corners().to_vec(), b.corners().to_vec());
    a.sort_by_key(key);
    b.sort_by_key(key);
    a.iter().zip(&b).all(|(p, q)| (*p - *q).hypot() < 1e-6)
}

#[test]
fn 負の倍率で反転しても矩形のままでundoで元通り() {
    let rect = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.5);
    let mut editor = editor_with_shapes(vec![Shape::Rect(rect)]);
    editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();

    // 100% から 199 押しで -100% (0 を1つ飛ばす)。中心を軸に左右反転。
    feed(&mut editor, "S199h");
    assert_eq!(
        editor.transform_label().as_deref(),
        Some("SCALE -100%, 100%")
    );
    feed(&mut editor, "<Esc>");
    let Shape::Rect(flipped) = editor.document.nth_leaf(0).unwrap().shape else {
        panic!("反転で矩形がパスへ降格した");
    };
    let center = rect.center().to_vec2();
    let mirror = Affine::translate(center)
        * Affine::scale_non_uniform(-1.0, 1.0)
        * Affine::translate(-center);
    let mut expected = rect;
    expected.rotation = -rect.rotation;
    // 鏡に映した矩形は、回転の向きを反転させた矩形と同じ形になる。
    assert!(same_corners(flipped, expected));
    assert!(same_corners(
        flipped,
        RotatedRect::new(rect.rect, rect.rotation)
            .transformed(mirror)
            .unwrap()
    ));

    feed(&mut editor, "u");
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().shape,
        Shape::Rect(rect)
    );
}

#[test]
fn 負の倍率で反転しても楕円のまま() {
    let ellipse = Ellipse::new(Point::new(200.0, 200.0), Vec2::new(48.0, 24.0), 0.5);
    let mut editor = editor_with_shapes(vec![Shape::Ellipse(ellipse)]);
    editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();

    feed(&mut editor, "S199h<Esc>");
    let Shape::Ellipse(flipped) = editor.document.nth_leaf(0).unwrap().shape else {
        panic!("反転で楕円でなくなった");
    };
    let (radii, rotation) = flipped.radii_and_rotation();
    assert!((radii - Vec2::new(48.0, 24.0)).hypot() < 1e-9);
    // 回転の向きが反転する (半回転ぶんの違いは同じ楕円)。
    let diff = (rotation + 0.5).rem_euclid(std::f64::consts::PI);
    assert!(
        diff < 1e-9 || std::f64::consts::PI - diff < 1e-9,
        "{rotation}"
    );
    assert!((flipped.center() - ellipse.center()).hypot() < 1e-9);

    feed(&mut editor, "u");
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().shape,
        Shape::Ellipse(ellipse)
    );
}

#[test]
fn 反転した図形はsvgの往復でも図形のまま() {
    let dir = TempDir::new();
    let rect = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.5);
    let ellipse = Ellipse::new(Point::new(400.0, 300.0), Vec2::new(48.0, 24.0), 0.3);
    let mut editor = editor_with_shapes(vec![Shape::Rect(rect), Shape::Ellipse(ellipse)]);
    editor.cursor = Point::new(40.0, 40.0);
    feed(&mut editor, "<C-v>G$:scale -100%<CR>"); // 両軸を反転
    feed(&mut editor, "gv:set gridwidth=8<CR>");
    editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();
    feed(&mut editor, "S199k<Esc>"); // 矩形を上下にも反転

    let path = dir.join("mirror.svg");
    feed(&mut editor, &format!(":w {}<CR>", path.display()));
    let svg = std::fs::read_to_string(&path).unwrap();
    assert!(svg.contains("<rect"), "{svg}");
    assert!(svg.contains("<ellipse"), "{svg}");
    assert!(!svg.contains("<path"), "{svg}");

    let reread = crate::svg::read_file(&path).unwrap();
    let before: Vec<Shape> = editor.document.objects().map(|o| o.shape.clone()).collect();
    let after: Vec<Shape> = reread.document.objects().map(|o| o.shape.clone()).collect();
    match (&before[0], &after[0]) {
        (Shape::Rect(a), Shape::Rect(b)) => assert!(same_corners(*a, *b)),
        other => panic!("矩形のまま往復しない: {other:?}"),
    }
    match (&before[1], &after[1]) {
        (Shape::Ellipse(a), Shape::Ellipse(b)) => {
            let ((ra, _), (rb, _)) = (a.radii_and_rotation(), b.radii_and_rotation());
            assert!((ra - rb).hypot() < 1e-6);
            assert!((a.center() - b.center()).hypot() < 1e-6);
        }
        other => panic!("楕円のまま往復しない: {other:?}"),
    }
}

#[test]
fn scaleに0は渡せず負は受け付ける() {
    let rect = Rect::new(96.0, 96.0, 160.0, 128.0);
    let mut editor = editor_with_shapes(vec![Shape::rect(rect)]);
    editor.cursor = Point::new(96.0, 96.0);
    for zero in [":scale 0<CR>", ":scale 0%<CR>"] {
        feed(&mut editor, zero);
        assert!(has_error(&editor), "{zero}");
    }
    assert!(!editor.is_modified());

    feed(&mut editor, ":scale -50%<CR>");
    assert!(editor.message().is_none_or(|m| !m.is_error));
    let Shape::Rect(scaled) = editor.document.nth_leaf(0).unwrap().shape else {
        panic!("矩形のまま残らない");
    };
    assert!((scaled.rect.width() - 32.0).abs() < 1e-9);
    assert!(
        (scaled.center() - rect.center()).hypot() < 1e-9,
        "中心を軸に縮む"
    );
}

#[test]
fn 潰すほど縮めてもundoで元に戻りnanにならない() {
    // 逆行列で戻していた頃は、倍率 0 の変形を undo すると座標が NaN になった。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    let before = editor.document.nth_leaf(0).unwrap().clone();

    feed(&mut editor, "S100h<Esc>u");
    let after = editor.document.nth_leaf(0).unwrap();
    assert!(all_finite(after));
    assert_eq!(after.shape, before.shape, "形はビット単位で元通り");
}

#[test]
fn 降格した矩形もundoで矩形に戻る() {
    // 回転した矩形を軸ごとに拡大するとせん断が入り、パスへ降格する。
    // 逆行列で戻していた頃は、undo してもパスのままだった。
    let rect = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.5);
    let mut editor = editor_with_shapes(vec![Shape::Rect(rect)]);
    editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();

    feed(&mut editor, "S50l<Esc>");
    assert!(
        matches!(editor.document.nth_leaf(0).unwrap().shape, Shape::Path(_)),
        "前提: 非一様な拡大で降格する"
    );
    feed(&mut editor, "u");
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().shape,
        Shape::Rect(rect)
    );
}

#[test]
fn 変形のプレビューはドキュメントを書き換えない() {
    let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "m5l");
    // ドキュメントは変形前のまま
    assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)]);
    // 描画にはプレビューの姿が出る
    let shown: Vec<Point> = editor.visible_leaves().map(|leaf| leaf.anchor()).collect();
    assert_eq!(shown, vec![Point::new(136.0, 96.0)]);
    assert!(!editor.is_modified(), "確定するまで未保存にならない");

    feed(&mut editor, "<Esc>");
    assert_eq!(anchors(&editor), vec![Point::new(136.0, 96.0)]);
    let shown: Vec<Point> = editor.visible_leaves().map(|leaf| leaf.anchor()).collect();
    assert_eq!(shown, anchors(&editor), "確定後はドキュメントと一致する");
    assert!(editor.is_modified());
}

#[test]
fn 量を指定せずに確定しても未保存にならない() {
    // 以前はプレビューがドキュメントを書き換えて変更の旗を立てていたので、
    // `m<Esc>` だけで `:q` が拒否された。
    for keys in ["m<Esc>", "s<Esc>", "m5l5h<Esc>", "r10l10h<Esc>"] {
        let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, keys);
        assert!(!editor.is_modified(), "{keys} で未保存になった");
        feed(&mut editor, ":q<CR>");
        assert!(editor.should_quit(), "{keys} のあと :q が拒否された");
    }
}

#[test]
fn undoで保存した時点へ戻れば未保存ではなくなる() {
    let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "m5l<Esc>");
    assert!(editor.is_modified());
    feed(&mut editor, "u");
    assert!(!editor.is_modified());
}

#[test]
fn 変形中のエラーは確定の仕方を案内する() {
    // ESC で確定、取り消しは u (M7)。古い案内 (Enter で確定、ESC で取消) を出さない。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "s50+x");
    let message = editor.message().expect("エラーが出る");
    assert!(message.is_error);
    assert!(message.text.contains("ESC to confirm"), "{}", message.text);
    assert!(!message.text.contains("cancel"), "{}", message.text);
}

#[test]
fn ビジュアルから数値指定変形を選択集合へ当てる() {
    // 以前は `:` でビジュアルを抜けると選択が消え、選択集合への分岐に届かなかった。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v8j:move 32 0<CR>");
    assert_eq!(
        anchors(&editor),
        vec![Point::new(128.0, 96.0), Point::new(128.0, 160.0)]
    );
    feed(&mut editor, "u");
    assert_eq!(
        anchors(&editor),
        vec![Point::new(96.0, 96.0), Point::new(96.0, 160.0)],
        "まとめて1つの undo 単位"
    );
}

#[test]
fn 変形中は変形モードにいる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v");
    feed(&mut editor, "r");
    assert_eq!(editor.mode(), Mode::Transform);
    assert!(
        editor.selection().is_empty(),
        "掴んだ時点で選択は消費される"
    );
    feed(&mut editor, "<Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
    feed(&mut editor, "gv");
    assert_eq!(editor.selection().len(), 1);
}

#[test]
fn コマンドラインからの数値指定変形() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, ":move 40 16<CR>");
    assert_eq!(anchors(&editor), vec![Point::new(136.0, 112.0)]);

    feed(&mut editor, "u");
    assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)]);
}

#[test]
fn 対象がなければ数値指定変形はエラーになる() {
    let mut editor = editor_at(400.0, 400.0);
    feed(&mut editor, ":move 8 8<CR>");
    assert!(has_error(&editor));
}

const RECT: Rect = Rect::new(80.0, 80.0, 160.0, 120.0);

fn editor_with_shape(shape: Shape) -> Editor {
    let mut editor = Editor::default();
    let mut layer = editor.document.new_layer("layer0");
    layer.push(editor.document.new_object(shape, Style::default()));
    editor.document.replace_layers(vec![layer]);
    editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();
    editor
}

fn rect_of(editor: &Editor) -> RotatedRect {
    match editor.document.nth_leaf(0).unwrap().shape {
        Shape::Rect(rect) => rect,
        ref other => panic!("矩形のまま残らない: {other:?}"),
    }
}

#[test]
fn 左右に反転した軸平行な矩形は回転を持たない() {
    let mut editor = editor_with_shape(Shape::rect(RECT));
    feed(&mut editor, "S199h<Esc>");
    let flipped = rect_of(&editor);
    assert!(flipped.rotation.abs() < 1e-12, "{flipped:?}");
    assert!((flipped.rect.width() - 80.0).abs() < 1e-6, "{flipped:?}");
    // 代表点は見た目の左上の角。反対の角 (右下) へ移らない。
    let anchor = editor.document.nth_leaf(0).unwrap().anchor();
    assert!(close(anchor, Point::new(80.0, 80.0)), "{anchor:?}");
    // `w` もそこへ着く
    feed(&mut editor, "gg0w");
    assert!(close(editor.cursor(), Point::new(80.0, 80.0)));

    let svg = crate::svg::to_svg(&editor.document);
    assert!(!svg.contains("transform"), "{svg}");
}

#[test]
fn 上下や両軸の反転でも回転を持たない() {
    for keys in ["S199k<Esc>", ":scale -100<CR>"] {
        let mut editor = editor_with_shape(Shape::rect(RECT));
        feed(&mut editor, keys);
        let flipped = rect_of(&editor);
        assert!(flipped.rotation.abs() < 1e-12, "{keys}: {flipped:?}");
        assert!(
            close(flipped.rect.origin(), RECT.origin()),
            "{keys}: {flipped:?}"
        );
    }
}

#[test]
fn 回した矩形の反転は逆向きの回転になる() {
    let rect = RotatedRect::new(RECT, 0.5);
    let mut editor = editor_with_shape(Shape::Rect(rect));
    feed(&mut editor, "S199h<Esc>");
    let flipped = rect_of(&editor);
    assert!((flipped.rotation + 0.5).abs() < 1e-9, "{flipped:?}");
    // 代表点は「逆向きに回した同じ矩形」の左上の角
    let expected = RotatedRect::new(RECT, -0.5);
    let anchor = editor.document.nth_leaf(0).unwrap().anchor();
    assert!(
        (anchor - expected.affine() * RECT.origin()).hypot() < 1e-3,
        "{anchor:?}"
    );
}

#[test]
fn 反転した矩形はundoで元に戻りsvgの往復で回転を持たない() {
    let mut editor = editor_with_shape(Shape::rect(RECT));
    feed(&mut editor, "S199h<Esc>");
    let flipped = rect_of(&editor);

    let reread = crate::svg::from_svg(&crate::svg::to_svg(&editor.document)).unwrap();
    let Shape::Rect(back) = reread.nth_leaf(0).unwrap().shape else {
        panic!("矩形のまま往復しない");
    };
    assert_eq!(back.rotation, 0.0);
    assert!(close(back.rect.origin(), flipped.rect.origin()));
    assert!((back.rect.width() - flipped.rect.width()).abs() < 1e-6);

    feed(&mut editor, "u");
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().shape,
        Shape::rect(RECT)
    );
}

#[test]
fn 反転した軸平行な楕円も回転を持たず代表点は右端のまま() {
    let ellipse = Ellipse::new(Point::new(200.0, 200.0), Vec2::new(48.0, 24.0), 0.0);
    let mut editor = editor_with_shape(Shape::Ellipse(ellipse));
    feed(&mut editor, "S199h<Esc>");
    let Shape::Ellipse(flipped) = editor.document.nth_leaf(0).unwrap().shape else {
        panic!("楕円のまま残らない");
    };
    let (radii, rotation) = flipped.radii_and_rotation();
    assert!(rotation.abs() < 1e-12, "{rotation}");
    assert!((radii.x - 48.0).abs() < 1e-6);
    let anchor = editor.document.nth_leaf(0).unwrap().anchor();
    assert!(close(anchor, Point::new(248.0, 200.0)), "{anchor:?}");
    let svg = crate::svg::to_svg(&editor.document);
    assert!(!svg.contains("transform"), "{svg}");
}
