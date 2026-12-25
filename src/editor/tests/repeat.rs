//! `.` (§4.1、§4.3)。対象は再生のたびに解決し直す。

use super::*;

#[test]
fn ドットで削除を別のオブジェクトに繰り返す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 304.0);

    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "dd");
    assert_eq!(editor.document.leaf_count(), 1);

    // 別のオブジェクトへ移って `.` を押すと、そちらが対象になる
    editor.cursor = Point::new(96.0, 304.0);
    feed(&mut editor, ".");
    assert_eq!(editor.document.leaf_count(), 0);
}

#[test]
fn ドットで変形を繰り返す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // 幅16
    draw_line(&mut editor, 96.0, 304.0);

    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "s100+<CR>");
    let first = editor.document.nth_leaf(0).unwrap().bounding_box();
    assert!((first.x1 - first.x0 - 32.0).abs() < 1e-6);

    editor.cursor = Point::new(96.0, 304.0);
    feed(&mut editor, ".");
    let second = editor.document.nth_leaf(1).unwrap().bounding_box();
    assert!(
        (second.x1 - second.x0 - 32.0).abs() < 1e-6,
        "同じ倍率が効く"
    );
}

#[test]
fn ドットでペーストを繰り返す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "yy");

    editor.cursor = Point::new(200.0, 200.0);
    feed(&mut editor, "P");
    editor.cursor = Point::new(300.0, 300.0);
    feed(&mut editor, ".");
    assert_eq!(editor.document.leaf_count(), 3);
    assert_eq!(anchors(&editor)[2], Point::new(300.0, 300.0));
}

#[test]
fn ドットはヤンクを繰り返さない() {
    // ヤンクはドキュメントを変えないので編集ではない (vim と同じ)。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 304.0);

    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "dd");
    assert_eq!(editor.document.leaf_count(), 1);

    // 2本目をヤンクしても、直前の編集は `dd` のまま
    editor.cursor = Point::new(96.0, 304.0);
    feed(&mut editor, "yy");
    feed(&mut editor, ".");
    assert_eq!(editor.document.leaf_count(), 0, "dd が繰り返された");
}

#[test]
fn 繰り返す編集がなければエラーになる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, ".");
    assert!(has_error(&editor));
}

#[test]
fn ドットの再生では直前の編集が入れ替わらない() {
    let mut editor = Editor::default();
    for i in 0..3 {
        draw_line(&mut editor, 96.0, 96.0 + f64::from(i) * 200.0);
    }
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "dd");

    // 何度押しても `dd` が繰り返される
    editor.cursor = Point::new(96.0, 296.0);
    feed(&mut editor, ".");
    editor.cursor = Point::new(96.0, 496.0);
    feed(&mut editor, ".");
    assert_eq!(editor.document.leaf_count(), 0);
}

fn fill_at(editor: &Editor, z: usize) -> Option<Color> {
    editor.document.nth_leaf(z).unwrap().style.fill
}

#[test]
fn ドットでfillを塗り回せる() {
    let mut editor = editor_with_rects(3);
    feed(&mut editor, ":fill #00ff00<CR>");
    assert_eq!(fill_at(&editor, 0), Some(GREEN));
    assert_eq!(fill_at(&editor, 1), None);

    feed(&mut editor, "w.w.");
    assert!(editor.message().is_none_or(|m| !m.is_error));
    for z in 0..3 {
        assert_eq!(fill_at(&editor, z), Some(GREEN), "{z} 番目");
    }
    // 1回の `.` は1つの undo 単位
    feed(&mut editor, "u");
    assert_eq!(fill_at(&editor, 2), None);
    assert_eq!(fill_at(&editor, 1), Some(GREEN));
}

#[test]
fn ドットでstrokeを線幅ごと繰り返す() {
    let mut editor = editor_with_rects(2);
    feed(&mut editor, ":stroke #00ff00 5<CR>w.");
    let style = editor.document.nth_leaf(1).unwrap().style;
    assert_eq!(style.stroke, Some(GREEN));
    assert_eq!(style.stroke_width, 5.0);
}

#[test]
fn ドットでscaleとrotateを繰り返す() {
    let mut editor = editor_with_rects(2);
    // 拡大した1つ目からはカーソルが外れるので、2つ目へは直接移る
    feed(&mut editor, ":scale 200<CR>");
    editor.cursor = Point::new(96.0, 176.0);
    feed(&mut editor, ".");
    let b = editor.document.nth_leaf(1).unwrap().bounding_box();
    assert!((b.width() - 128.0).abs() < 1e-6, "{b:?}");

    let mut editor = editor_with_rects(2);
    feed(&mut editor, ":rotate 30<CR>w.");
    let Shape::Rect(rect) = editor.document.nth_leaf(1).unwrap().shape else {
        panic!("矩形のまま回る");
    };
    assert!((rect.rotation - 30f64.to_radians()).abs() < 1e-9);
}

#[test]
fn ビジュアルから実行したfillもドットではカーソル直下に効く() {
    let mut editor = editor_with_rects(3);
    // 上の2つを選んで塗る
    feed(&mut editor, "vw:fill #00ff00<CR>");
    assert_eq!(fill_at(&editor, 0), Some(GREEN));
    assert_eq!(fill_at(&editor, 1), Some(GREEN));
    // ノーマルで `.` を押すと、そのときのカーソル直下が対象になる
    feed(&mut editor, "w.");
    assert_eq!(fill_at(&editor, 2), Some(GREEN));
}

#[test]
fn ドットで繰り返すfillは対象が無ければエラーで何も変えない() {
    let mut editor = editor_with_rects(1);
    feed(&mut editor, ":fill #00ff00<CR>");
    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, ".");
    assert!(has_error(&editor));
}

#[test]
fn 設定や保存はドットの対象にならない() {
    let dir = TempDir::new();
    // ドキュメントの中身を変えないものは覚えない (vim がヤンクを覚えないのと同じ)。
    let mut editor = editor_with_rects(3);
    feed(&mut editor, ":fill #00ff00<CR>");
    let path = dir.join("ex-repeat.svg");
    feed(&mut editor, ":set fill=#ff0000<CR>");
    feed(&mut editor, ":set gridwidth=8<CR>");
    feed(&mut editor, &format!(":w {}<CR>", path.display()));
    feed(&mut editor, "w.");
    assert_eq!(
        fill_at(&editor, 1),
        Some(GREEN),
        "直前の編集は :fill のまま"
    );
}

#[test]
fn 失敗したコマンドは直前の編集を置き換えない() {
    let mut editor = editor_with_rects(2);
    feed(&mut editor, ":fill #00ff00<CR>");
    feed(&mut editor, ":fill #zzz<CR>");
    assert!(has_error(&editor));
    feed(&mut editor, "w.");
    assert_eq!(fill_at(&editor, 1), Some(GREEN));
}

#[test]
fn resizeはドットの対象にならない() {
    let mut editor = editor_with_rects(2);
    feed(&mut editor, "dd:resize 400x300<CR>");
    // 残った1つ (元の2番目) へ移って `.` を押すと `dd` が繰り返される
    feed(&mut editor, "w.");
    assert_eq!(editor.document.leaf_count(), 0);
}

/// i 番目に作った矩形の ID。既定のレイヤーと差し替えたレイヤーが 0 と 1 を取っているので 2 から。
fn id(i: u64) -> ObjectId {
    ObjectId(i + 2)
}

/// z順に並べた、作った順の番号。
fn order(editor: &Editor) -> Vec<u64> {
    editor
        .document
        .objects()
        .map(|o| o.id.0 - id(0).0)
        .collect()
}

fn fill_of(editor: &Editor, i: u64) -> Option<Color> {
    editor.document.object_by_id(id(i)).unwrap().style.fill
}

#[test]
fn 選択集合にfillを繰り返して選択を消費する() {
    let mut editor = editor_with_rects(4);
    on(&mut editor, 0);
    feed(&mut editor, ":fill #00ff00<CR>");
    on(&mut editor, 1);
    feed(&mut editor, "vw.");
    assert_eq!(editor.mode(), Mode::Normal, "成功したらノーマルへ戻る");
    assert!(editor.selection().is_empty());
    assert_eq!(fill_of(&editor, 1), Some(GREEN));
    assert_eq!(fill_of(&editor, 2), Some(GREEN));
    assert_eq!(fill_of(&editor, 3), None);
    // 消費した選択は gv で戻せる
    feed(&mut editor, "gv");
    assert_eq!(editor.selection(), &[id(1), id(2)]);
}

#[test]
fn モーションを取った削除も選択集合に対して繰り返す() {
    // `dw` は 0 と 1 を消す。ビジュアルの `.` は線分ではなく選択集合 (3 だけ) を消す。
    let mut editor = editor_with_rects(5);
    on(&mut editor, 0);
    feed(&mut editor, "dw");
    assert_eq!(order(&editor), vec![2, 3, 4]);
    on(&mut editor, 3);
    feed(&mut editor, "v.");
    assert_eq!(order(&editor), vec![2, 4]);
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn xも選択集合を消す() {
    let mut editor = editor_with_rects(4);
    on(&mut editor, 0);
    feed(&mut editor, "x");
    on(&mut editor, 1);
    feed(&mut editor, "vw.");
    assert_eq!(order(&editor), vec![3]);
    // 1回の `.` は1つの undo 単位
    feed(&mut editor, "u");
    assert_eq!(order(&editor), vec![1, 2, 3]);
}

#[test]
fn 段数ごと重なり順の変更を繰り返す() {
    let mut editor = editor_with_rects(5);
    on(&mut editor, 4);
    feed(&mut editor, "2<lt><lt>");
    assert_eq!(order(&editor), vec![0, 1, 4, 2, 3]);
    // 2 と 3 (z順で末尾の2つ) を選んで2段後ろへ
    on(&mut editor, 2);
    feed(&mut editor, "v10j.");
    assert_eq!(order(&editor), vec![0, 2, 3, 1, 4]);
}

#[test]
fn 変形を選択集合に繰り返す() {
    let mut editor = editor_with_rects(3);
    on(&mut editor, 0);
    feed(&mut editor, "m2l<Esc>");
    on(&mut editor, 1);
    feed(&mut editor, "vw.");
    let xs: Vec<f64> = editor
        .document
        .objects()
        .map(|o| o.bounding_box().x0)
        .collect();
    assert_eq!(xs, vec![112.0, 112.0, 112.0]);
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn 選択が空ならエラーでビジュアルのまま残る() {
    let mut editor = editor_with_rects(2);
    on(&mut editor, 0);
    feed(&mut editor, ":fill #00ff00<CR>");
    // 何も囲まない矩形選択
    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "<C-v>l.");
    assert!(has_error(&editor));
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(fill_of(&editor, 1), None, "カーソル直下にも落ちない");
}

#[test]
fn 繰り返す編集がなければエラーでビジュアルのまま残る() {
    let mut editor = editor_with_rects(2);
    on(&mut editor, 0);
    feed(&mut editor, "v.");
    assert!(has_error(&editor));
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection(), &[id(0)]);
}

#[test]
fn ペーストはカーソル位置へ貼って選択を終える() {
    // ペーストは対象を取らないので、選択に関係なくカーソル位置へ貼る。
    let mut editor = editor_with_rects(2);
    on(&mut editor, 0);
    feed(&mut editor, "yy");
    editor.cursor = Point::new(400.0, 96.0);
    feed(&mut editor, "P");
    on(&mut editor, 1);
    feed(&mut editor, "v.");
    assert_eq!(editor.document.leaf_count(), 4);
    assert_eq!(editor.mode(), Mode::Normal);
    let last = editor.document.nth_leaf(3).unwrap().anchor();
    assert_eq!(last, Point::new(96.0, 176.0));
}

#[test]
fn ドットで数値指定の変形を繰り返す() {
    let mut editor = editor_with_rects(1);
    feed(&mut editor, ":move 16 0<CR>");
    assert_eq!(editor.document.nth_leaf(0).unwrap().anchor().x, 112.0);
    feed(&mut editor, ".");
    assert_eq!(editor.document.nth_leaf(0).unwrap().anchor().x, 128.0);
}

#[test]
fn ドットで繰り返したmはカーソルも運ぶ() {
    let mut editor = editor_with_rects(1);
    feed(&mut editor, "m2l<Esc>");
    assert_eq!(editor.cursor(), Point::new(112.0, 96.0));
    feed(&mut editor, ".");
    assert_eq!(editor.cursor(), Point::new(128.0, 96.0));
    assert_eq!(editor.document.nth_leaf(0).unwrap().anchor().x, 128.0);
}
