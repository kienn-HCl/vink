//! ヒントジャンプ (§4.1): `f`、`F`、オペレータの後ろの `f`。

use super::*;

#[test]
fn fでオブジェクトへ飛ぶ() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 304.0);
    editor.cursor = Point::new(0.0, 0.0);

    feed(&mut editor, "f");
    assert_eq!(editor.hints().unwrap().hints.len(), 2);
    // 2個なので1文字ラベル。2つ目を選ぶ。
    let second = editor.hints().unwrap().hints[1].label.clone();
    feed(&mut editor, &second);
    assert!(editor.hints().is_none());
    assert_eq!(editor.cursor(), Point::new(296.0, 304.0));
}

#[test]
fn オブジェクトがなければfはエラー() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "f");
    assert!(editor.hints().is_none());
    assert!(has_error(&editor));
}

#[test]
fn escでヒントを取り消す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(0.0, 0.0);

    feed(&mut editor, "f");
    assert!(editor.hints().is_some());
    feed(&mut editor, "<Esc>");
    assert!(editor.hints().is_none());
    assert_eq!(editor.cursor(), Point::new(0.0, 0.0), "カーソルは動かない");
}

#[test]
fn ビジュアルモードのfは選択に追加する() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 304.0);
    editor.cursor = Point::new(0.0, 0.0);

    feed(&mut editor, "v");
    assert_eq!(editor.selection().len(), 0);
    feed(&mut editor, "f");
    let second = editor.hints().unwrap().hints[1].label.clone();
    feed(&mut editor, &second);

    assert_eq!(editor.selection().len(), 1, "飛ばずに選択へ入る");
    assert_eq!(editor.cursor(), Point::new(0.0, 0.0), "カーソルは動かない");
    assert_eq!(editor.mode(), Mode::Visual);
}

#[test]
fn ヒント中の他の打鍵は取り消しになる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    feed(&mut editor, "f");
    // ラベルにならない打鍵
    feed(&mut editor, "1");
    assert!(editor.hints().is_none());
}

#[test]
fn ドローモードのfで飛んだ先から線を繋げる() {
    // モーションはどのモードでも同じ (§4.1)。作図中に `f` で既存の図形へ飛び、
    // そこで `Space` を打てば、その代表点に線が繋がる。
    let mut editor = Editor::default();
    draw_line(&mut editor, 296.0, 304.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "i");
    feed(&mut editor, "f");
    let label = editor.hints().unwrap().hints[0].label.clone();
    feed(&mut editor, &label);
    assert_eq!(editor.mode(), Mode::Draw, "ドローモードのまま");
    assert_eq!(editor.cursor(), Point::new(296.0, 304.0));
    feed(&mut editor, "<Space><Esc>");

    assert_eq!(
        object_path(&editor, 1),
        vec![
            PathEl::MoveTo(Point::new(96.0, 96.0)),
            PathEl::LineTo(Point::new(296.0, 304.0)),
        ]
    );
}

/// 出ているラベルのうち、その点を指すもの。
fn label_for_point(editor: &Editor, point: Point) -> String {
    editor
        .hints()
        .expect("ヒントが出ている")
        .hints
        .iter()
        .find(|hint| hint.target == HintTarget::Point(point))
        .unwrap_or_else(|| panic!("{point:?} にラベルが無い"))
        .label
        .clone()
}

#[test]
fn 矩形の注目点にラベルが出て選んだ点へ飛ぶ() {
    let mut editor = editor_with_rects(1);
    feed(&mut editor, "F");
    let hints = editor.hints().unwrap();
    assert_eq!(hints.hints.len(), 9, "角4つ、辺の中点4つ、中心");
    // ラベルは指す点そのものに置く
    assert!(
        hints
            .hints
            .iter()
            .all(|h| h.target == HintTarget::Point(h.at))
    );

    let center = label_for_point(&editor, Point::new(128.0, 112.0));
    feed(&mut editor, &center);
    assert!(editor.hints().is_none());
    assert_eq!(editor.cursor(), Point::new(128.0, 112.0));
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn 対象が無ければfはエラーでヒントを出さない() {
    let mut editor = editor_with_rects(1);
    editor.cursor = Point::new(400.0, 304.0);
    feed(&mut editor, "F");
    assert!(editor.hints().is_none());
    let message = editor.message().unwrap();
    assert!(message.is_error);
    assert_eq!(message.text, "no object under the cursor");
}

#[test]
fn 回転した矩形では回転後の角へ飛び丸めない() {
    let mut editor = editor_with_rects(1);
    feed(&mut editor, "R30l<Esc>");
    let object = editor.document.objects().next().unwrap().clone();
    let Shape::Rect(rect) = object.shape else {
        panic!("矩形のまま");
    };
    let corner = rect.corners()[2];
    assert_ne!(corner.x % DEFAULT_GRID, 0.0, "前提: 角が格子から外れている");

    editor.cursor = object.anchor();
    feed(&mut editor, "F");
    let label = label_for_point(&editor, corner);
    feed(&mut editor, &label);
    assert_eq!(editor.cursor(), corner, "着地は丸めない (§3.2)");
    // 次の位置モーションで格子へ戻る
    feed(&mut editor, "l");
    assert_eq!(editor.cursor().x % DEFAULT_GRID, 0.0);
}

#[test]
fn ドローモードでfで飛んだ角へ線を繋げる() {
    // 図形どうしを繋ぐための道具 (§4.1)。矩形の右下の角から線を引き出す。
    let mut editor = editor_with_rects(1);
    feed(&mut editor, "i");
    feed(&mut editor, "F");
    let label = label_for_point(&editor, Point::new(160.0, 128.0));
    feed(&mut editor, &label);
    assert_eq!(editor.mode(), Mode::Draw);
    // 1本目: 左上の角 → 右下の角
    feed(&mut editor, "<Space>");
    // 右下の角から右へ伸ばす
    feed(&mut editor, "4l<Space><Esc>");
    let object = editor.document.objects().last().unwrap();
    let Shape::Path(path) = &object.shape else {
        panic!("パスになる");
    };
    assert_eq!(
        path.elements(),
        &[
            PathEl::MoveTo(Point::new(96.0, 96.0)),
            PathEl::LineTo(Point::new(160.0, 128.0)),
            PathEl::LineTo(Point::new(192.0, 128.0)),
        ]
    );
}

#[test]
fn パスは頂点と線分の中点() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i8l<Space>4j<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "F");
    let targets: Vec<HintTarget> = editor
        .hints()
        .unwrap()
        .hints
        .iter()
        .map(|h| h.target)
        .collect();
    assert_eq!(
        targets,
        [
            (96.0, 96.0),
            (160.0, 96.0),
            (160.0, 128.0),
            (128.0, 96.0),
            (160.0, 112.0)
        ]
        .map(|(x, y)| HintTarget::Point(Point::new(x, y)))
    );
}

#[test]
fn 楕円は四分点と中心() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "iE8l4j<Space><Esc>");
    // 代表点は右の四分点 (160, 112)
    editor.cursor = Point::new(160.0, 112.0);
    feed(&mut editor, "F");
    let targets: Vec<HintTarget> = editor
        .hints()
        .unwrap()
        .hints
        .iter()
        .map(|h| h.target)
        .collect();
    assert_eq!(
        targets,
        [
            (160.0, 112.0),
            (128.0, 128.0),
            (96.0, 112.0),
            (128.0, 96.0),
            (128.0, 112.0)
        ]
        .map(|(x, y)| HintTarget::Point(Point::new(x, y)))
    );
}

#[test]
fn escで取り消せる() {
    let mut editor = editor_with_rects(1);
    feed(&mut editor, "F<Esc>");
    assert!(editor.hints().is_none());
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
}

#[test]
fn 注目点への跳躍はジャンプリストに積む() {
    let mut editor = editor_with_rects(1);
    feed(&mut editor, "F");
    let label = label_for_point(&editor, Point::new(160.0, 128.0));
    feed(&mut editor, &label);
    feed(&mut editor, "<C-o>");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
}

#[test]
fn ビジュアルモードでは点へ飛び経路が選択に効く() {
    // `f` と違い、選択への追加ではなく移動。動いた経路は普通のモーションと同じく
    // 通過ルールで選択に積まれる。
    let mut editor = editor_with_rects(1);
    // 矩形の中心と右下の角を結ぶ線分の上に、別の線を置く
    editor.cursor = Point::new(144.0, 112.0);
    feed(&mut editor, "i2j<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v");
    assert_eq!(editor.selection().len(), 1, "押した時点のカーソル直下");
    feed(&mut editor, "F");
    let label = label_for_point(&editor, Point::new(160.0, 128.0));
    feed(&mut editor, &label);
    assert_eq!(editor.cursor(), Point::new(160.0, 128.0));
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection().len(), 2, "経路が掠めた線も入る");
}

#[test]
fn 重なっていればカーソルに近いほうの注目点を出す() {
    // 対象の決め方はカーソル直下と同じ (§9 の許容半径)。
    let mut editor = editor_with_rects(1);
    editor.cursor = Point::new(160.0, 136.0);
    feed(&mut editor, "i4l<Space><Esc>");
    editor.cursor = Point::new(160.0, 136.0);
    feed(&mut editor, "F");
    assert_eq!(
        editor.hints().unwrap().hints.len(),
        3,
        "線のほう (頂点2つと中点)"
    );
}

fn label_for_object(editor: &Editor, id: ObjectId) -> String {
    editor
        .hints()
        .expect("ヒントが出ている")
        .hints
        .iter()
        .find(|hint| hint.target == HintTarget::Object(id))
        .unwrap_or_else(|| panic!("{id:?} にラベルが無い"))
        .label
        .clone()
}

/// 葉の y の一覧 (z順)。
fn ys(editor: &Editor) -> Vec<f64> {
    editor
        .document
        .leaves()
        .map(|leaf| leaf.bounding_box().y0)
        .collect()
}

/// 縦に並べた線3本 (y = 96, 160, 304)。カーソルは (0, 0)。
fn three_lines() -> Editor {
    let mut editor = editor_at(0.0, 0.0);
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);
    draw_line(&mut editor, 96.0, 304.0);
    editor.cursor = Point::new(0.0, 0.0);
    editor
}

#[test]
fn dfは選んだ1つだけを消しカーソルとジャンプリストを変えない() {
    let mut editor = three_lines();
    let chosen = editor.document.nth_leaf(2).unwrap().id;
    feed(&mut editor, "df");
    let label = label_for_object(&editor, chosen);
    feed(&mut editor, &label);

    assert!(editor.hints().is_none());
    assert_eq!(ys(&editor), vec![96.0, 160.0], "間の線は残る");
    assert_eq!(editor.cursor(), Point::new(0.0, 0.0));
    assert!(editor.jumps.entries.is_empty(), "ジャンプリストに積まない");

    feed(&mut editor, "u");
    assert_eq!(ys(&editor), vec![96.0, 160.0, 304.0], "u 1回で戻る");
}

#[test]
fn yfで選んだ1つをヤンクして貼れる() {
    let mut editor = three_lines();
    let chosen = editor.document.nth_leaf(1).unwrap().id;
    feed(&mut editor, "yf");
    let label = label_for_object(&editor, chosen);
    feed(&mut editor, &label);
    assert_eq!(ys(&editor), vec![96.0, 160.0, 304.0], "ヤンクは消さない");

    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "p");
    assert_eq!(editor.document.leaf_count(), 4);
    // 貼ったものはヤンク時のカーソル (0, 0) との相対配置を保って (400, 400) へ移る。
    assert_eq!(ys(&editor).last(), Some(&560.0));
}

#[test]
fn オペレータのfは重なり順を1段だけ変える() {
    let mut editor = three_lines();
    let chosen = editor.document.nth_leaf(0).unwrap().id;
    feed(&mut editor, ">f");
    let label = label_for_object(&editor, chosen);
    feed(&mut editor, &label);
    assert_eq!(ys(&editor), vec![160.0, 96.0, 304.0]);

    feed(&mut editor, "u");
    let chosen = editor.document.nth_leaf(2).unwrap().id;
    feed(&mut editor, "<lt>f");
    let label = label_for_object(&editor, chosen);
    feed(&mut editor, &label);
    assert_eq!(ys(&editor), vec![96.0, 304.0, 160.0]);
}

#[test]
fn cfは文字ならテキストモード図形ならドローモードへ移る() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, ":text abc<CR>");
    let text = editor.document.nth_leaf(0).unwrap().id;
    editor.cursor = Point::new(0.0, 0.0);
    feed(&mut editor, "cf");
    let label = label_for_object(&editor, text);
    feed(&mut editor, &label);
    assert_eq!(editor.mode(), Mode::Text);

    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "iR8l8j<Space><Esc>");
    let rect = editor.document.nth_leaf(0).unwrap().id;
    editor.cursor = Point::new(0.0, 0.0);
    feed(&mut editor, "cf");
    let label = label_for_object(&editor, rect);
    feed(&mut editor, &label);
    assert_eq!(editor.mode(), Mode::Draw);
    assert_eq!(
        editor.cursor(),
        Point::new(96.0, 96.0),
        "cc と同じく始点へ移る"
    );
}

#[test]
fn dfのescと無いラベルは何も変えずドットも変えない() {
    let mut editor = three_lines();
    feed(&mut editor, "df");
    assert_eq!(editor.pending_display(), "df");
    feed(&mut editor, "<Esc>");
    assert!(editor.hints().is_none());
    assert_eq!(ys(&editor), vec![96.0, 160.0, 304.0]);
    assert!(editor.last_edit.is_none(), "`.` の記録は変えない");

    feed(&mut editor, "df");
    // 3候補のラベルは a s d なので、z はどのラベルにも合わない。
    feed(&mut editor, "z");
    let message = editor.message().unwrap();
    assert!(message.is_error);
    assert_eq!(message.text, "no such hint");
    assert_eq!(ys(&editor), vec![96.0, 160.0, 304.0]);
    assert!(editor.last_edit.is_none());

    // そのあと `f` は普通のジャンプに戻る。
    feed(&mut editor, "f");
    assert_eq!(editor.hints().unwrap().hints.len(), 3);
    let label = editor.hints().unwrap().hints[1].label.clone();
    feed(&mut editor, &label);
    assert_eq!(editor.cursor(), Point::new(96.0, 160.0));
}

#[test]
fn dfのあとのドットはカーソル直下を消す() {
    let mut editor = three_lines();
    editor.cursor = Point::new(96.0, 96.0);
    let chosen = editor.document.nth_leaf(2).unwrap().id;
    feed(&mut editor, "df");
    let label = label_for_object(&editor, chosen);
    feed(&mut editor, &label);
    assert_eq!(ys(&editor), vec![96.0, 160.0]);

    feed(&mut editor, ".");
    assert_eq!(ys(&editor), vec![160.0], "カーソル直下を消す");

    // カーソル直下に何も無ければエラー。
    feed(&mut editor, ".");
    let message = editor.message().unwrap();
    assert!(message.is_error);
    assert_eq!(message.text, "no object under the cursor");
    assert_eq!(ys(&editor), vec![160.0]);
}

#[test]
fn オペレータのfはfocusと隠したレイヤーを対象にしない() {
    let mut editor = editor_at(0.0, 0.0);
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 160.0);
    feed(&mut editor, "o2l<Space><Esc>");
    editor.cursor = Point::new(0.0, 0.0);

    feed(&mut editor, ":set focus<CR>df");
    let hints = editor.hints().unwrap();
    assert_eq!(hints.hints.len(), 1, "今のレイヤーの図形だけ");
    let HintTarget::Object(id) = hints.hints[0].target else {
        panic!("オブジェクトを指す");
    };
    assert_eq!(
        editor.document.layer_of(id),
        Some(editor.document.active_layer())
    );
    feed(&mut editor, "<Esc>");

    // オペレータの付かない `f` の候補は変えない。
    feed(&mut editor, "f");
    assert_eq!(editor.hints().unwrap().hints.len(), 2);
    feed(&mut editor, "<Esc>");

    // 隠したレイヤーにはラベルを付けない。
    feed(&mut editor, ":set nofocus<CR>:layerhide 1<CR>df");
    assert_eq!(editor.hints().unwrap().hints.len(), 1);
    feed(&mut editor, "<Esc>");
    feed(&mut editor, ":layerhide 2<CR>df");
    assert!(editor.hints().is_none());
    assert_eq!(editor.message().unwrap().text, "no objects to jump to");
}

#[test]
fn cfで画像を選ぶとエラーがステータスラインに出る() {
    let dir = TempDir::new();
    let path = dir.join("operator-hint.png");
    std::fs::write(&path, png(16, 16)).unwrap();
    let mut editor = editor_at(0.0, 0.0);
    feed(&mut editor, &format!(":image {}<CR>", path.display()));
    let id = editor.document.nth_leaf(0).unwrap().id;
    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "cf");
    let label = label_for_object(&editor, id);
    feed(&mut editor, &label);

    let message = editor.message().unwrap();
    assert!(message.is_error);
    assert_eq!(message.text, "c works on a single path, shape or text");
    assert_eq!(editor.mode(), Mode::Normal);
    assert_eq!(editor.document.leaf_count(), 1, "画像は消えない");
}

#[test]
fn マクロにdfを録って再生できる() {
    let mut editor = three_lines();
    feed(&mut editor, "qa");
    feed(&mut editor, "df");
    // 3本なので先頭のラベルは a。先頭を消す。
    feed(&mut editor, "a");
    feed(&mut editor, "q");
    assert_eq!(ys(&editor), vec![160.0, 304.0]);

    // 再生すると残りの先頭も同じく a なので、もう1本消える。
    feed(&mut editor, "@a");
    assert_eq!(ys(&editor), vec![304.0]);
    feed(&mut editor, "@a");
    assert!(ys(&editor).is_empty());
}

#[test]
fn オペレータのfはshowcmdにdfと出る() {
    let mut editor = three_lines();
    for (keys, shown) in [
        ("df", "df"),
        ("yf", "yf"),
        (">f", ">f"),
        ("<lt>f", "<f"),
        ("cf", "cf"),
    ] {
        feed(&mut editor, keys);
        assert_eq!(editor.pending_display(), shown, "{keys}");
        feed(&mut editor, "<Esc>");
        assert_eq!(editor.pending_display(), "", "{keys}");
    }
    // 普通の `f` は今までどおり何も出さない。ビジュアルの `f` も同じ。
    feed(&mut editor, "f");
    assert_eq!(editor.pending_display(), "");
    feed(&mut editor, "<Esc>");
    feed(&mut editor, "vf");
    assert_eq!(editor.pending_display(), "");
    feed(&mut editor, "<Esc><Esc>");
}
