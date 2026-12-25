//! オブジェクトを対象に取る操作 (§3.2、§4.1): 当たり判定、削除、ヤンクとペースト、undo、使わないカウント。

use super::*;

#[test]
fn カーソル直下のオブジェクトを判定する() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
    assert_eq!(z_under_cursor(&editor), Some(0));

    // 線から許容半径を超えて離れると外れる
    let radius = editor.hit_radius();
    editor.cursor = Point::new(96.0, 96.0 + radius * 2.0);
    assert_eq!(z_under_cursor(&editor), None);
    // 半径ぎりぎりなら拾う
    editor.cursor = Point::new(96.0, 96.0 + radius);
    assert_eq!(z_under_cursor(&editor), Some(0));
}

#[test]
fn グリッドを細かくしても画面の4pxぶんは掴める() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
    feed(&mut editor, ":set gridwidth=1<CR>");
    editor.cursor = Point::new(100.0, 100.0);
    assert_eq!(z_under_cursor(&editor), Some(0));
    editor.cursor = Point::new(100.0, 101.0);
    assert_eq!(z_under_cursor(&editor), None);

    // 拡大すれば同じ 4px が短い長さになり、細かく狙える。格子1つぶんよりは縮まない。
    editor.cursor = Point::new(100.0, 100.0);
    feed(&mut editor, "3zi");
    assert_eq!(z_under_cursor(&editor), None);
    feed(&mut editor, "20zi");
    assert_eq!(editor.hit_radius(), 1.0);
}

#[test]
fn 重なった線はz順で上のものを拾う() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    assert_eq!(z_under_cursor(&editor), Some(1));
}

#[test]
fn deは末尾までの線分が掠めたものを消す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "de");
    assert_eq!(anchors(&editor), vec![Point::new(296.0, 200.0)]);
}

#[test]
fn dwで次のオブジェクトを削除する() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);
    editor.cursor = Point::new(0.0, 400.0);

    feed(&mut editor, "dw");
    assert_eq!(editor.document.leaf_count(), 1);
    assert_eq!(anchors(&editor), vec![Point::new(296.0, 200.0)]);
}

#[test]
fn カウント付きのdwで複数まとめて削除する() {
    let mut editor = Editor::default();
    for i in 0..3 {
        draw_line(&mut editor, 96.0 + f64::from(i) * 200.0, 96.0);
    }
    editor.cursor = Point::new(0.0, 400.0);

    feed(&mut editor, "2dw");
    assert_eq!(editor.document.leaf_count(), 1);
    assert_eq!(anchors(&editor), vec![Point::new(496.0, 96.0)]);
}

#[test]
fn xでカーソル直下のオブジェクトを削除する() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);

    // 2本目の終点にカーソルが残っている
    feed(&mut editor, "x");
    assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)]);

    // 何も無いところで押しても何も起きない
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "x");
    assert_eq!(editor.document.leaf_count(), 1);
}

#[test]
fn 位置モーションは通過ルールで対象を決める() {
    // 掠める線分の上にあるものだけが対象 (§4.1)。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
    draw_line(&mut editor, 96.0, 304.0); // ずっと下

    // 上の線の始点から真下へ抜ける。下の線には届かない距離で止める。
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "d5j");
    assert_eq!(
        anchors(&editor),
        vec![Point::new(96.0, 304.0)],
        "通った線分が掠めたものだけ消える"
    );
}

#[test]
fn 通過ルールは掠めなければ対象にしない() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    // 線から許容半径を超えて離れた場所を横切る
    let radius = editor.hit_radius();
    editor.cursor = Point::new(96.0, 96.0 + radius * 4.0);
    feed(&mut editor, "d5l");
    assert_eq!(editor.document.leaf_count(), 1, "掠めていないので消えない");
}

#[test]
fn dwは経路上のオブジェクトをまとめて対象にする() {
    // 一直線に3本並べると、w のジャンプ線分が間のものも掠める。
    // vim の `dw` が単語間の空白ごと消すのと同じ近似 (§9)。
    let mut editor = Editor::default();
    for i in 0..3 {
        draw_line(&mut editor, 96.0 + f64::from(i) * 40.0, 96.0);
    }
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "2dw");
    assert_eq!(
        editor.document.leaf_count(),
        0,
        "出発点から2つ先まで、経路が通ったものすべて"
    );
}

#[test]
fn 離れて置かれていれば_dwは次の1つだけを消す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 304.0);

    // どちらにも乗っていない位置から、1本目だけを通る
    editor.cursor = Point::new(0.0, 96.0);
    feed(&mut editor, "dw");
    assert_eq!(anchors(&editor), vec![Point::new(296.0, 304.0)]);
}

#[test]
fn ヤンクしてカーソル位置に相対配置で貼る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);

    // 線の終点 (116,100) でヤンク
    editor.cursor = Point::new(112.0, 96.0);
    feed(&mut editor, "yy");
    assert_eq!(editor.document.leaf_count(), 1, "ヤンクは複製しない");

    // 別の場所へ移って貼ると、ヤンク時のカーソルからの相対位置が保たれる
    editor.cursor = Point::new(216.0, 296.0);
    feed(&mut editor, "p");
    assert_eq!(editor.document.leaf_count(), 2);
    assert_eq!(
        anchors(&editor),
        // 握った位置 (112,96) が (216,296) に来るので、始点は 16 手前
        vec![Point::new(96.0, 96.0), Point::new(200.0, 296.0)]
    );
}

#[test]
fn 大文字pは代表点をカーソルに合わせて貼る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    // 始点ではなく終点でヤンクしても、P の持ち手は代表点 (始点)
    editor.cursor = Point::new(112.0, 96.0);
    feed(&mut editor, "yy");

    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "P");
    assert_eq!(
        anchors(&editor),
        vec![Point::new(96.0, 96.0), Point::new(400.0, 400.0)],
        "貼り先の始点がカーソルに来る"
    );
}

#[test]
fn 始点でヤンクすると大文字小文字のpは一致する() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    // w で飛ぶとカーソルは代表点 (始点) に載る
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "wyy");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));

    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "p");
    let by_p = anchors(&editor);
    feed(&mut editor, "u");
    feed(&mut editor, "P");
    assert_eq!(anchors(&editor), by_p);
}

#[test]
fn 貼ったオブジェクトには新しいidが振られる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(112.0, 96.0);
    feed(&mut editor, "yyp");
    let ids: Vec<_> = editor.document.objects().map(|o| o.id).collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn 空のレジスタで貼るとエラーになる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "p");
    assert!(has_error(&editor));
    assert_eq!(editor.document.leaf_count(), 0);
}

#[test]
fn 削除した内容も貼り直せる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(112.0, 96.0);
    // ヤンクしてから削除
    feed(&mut editor, "yyx");
    assert_eq!(editor.document.leaf_count(), 0);

    editor.cursor = Point::new(200.0, 200.0);
    feed(&mut editor, "P");
    assert_eq!(anchors(&editor), vec![Point::new(200.0, 200.0)]);
}

#[test]
fn uで直前の描画を取り消しctrlrでやり直す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);
    assert_eq!(editor.document.leaf_count(), 2);

    feed(&mut editor, "u");
    assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)]);
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 0);

    feed(&mut editor, "<C-r><C-r>");
    assert_eq!(editor.document.leaf_count(), 2);
}

#[test]
fn 削除もundoで戻る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 200.0);
    feed(&mut editor, "x");
    assert_eq!(editor.document.leaf_count(), 1);

    feed(&mut editor, "u");
    assert_eq!(
        anchors(&editor),
        vec![Point::new(96.0, 96.0), Point::new(296.0, 200.0)],
        "並び順ごと戻る"
    );
}

#[test]
fn ペーストもundoで戻る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(112.0, 96.0);
    feed(&mut editor, "yyp");
    assert_eq!(editor.document.leaf_count(), 2);
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 1);
}

#[test]
fn これ以上戻れないときは知らせる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "u");
    assert!(editor.message().is_some_and(|m| !m.is_error));
    feed(&mut editor, "<C-r>");
    assert!(editor.message().is_some());
}

#[test]
fn undoで戻した状態から保存できる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    feed(&mut editor, "u");
    let svg = crate::svg::to_svg(&editor.document);
    assert!(!svg.contains("<path"), "取り消した線は書き出されない");
}

#[test]
fn 対象が無ければどの操作もエラーになる() {
    // 以前は m はエラー、x と dd は無反応、:fill はペンへ切り替わり、と割れていた。
    for keys in [
        "x",
        "dd",
        "yy",
        "dw",
        "m",
        "s",
        "R",
        ":fill #ff0000<CR>",
        ":stroke #ff0000<CR>",
        ":move 8 8<CR>",
    ] {
        let mut editor = editor_at(400.0, 400.0);
        feed(&mut editor, keys);
        assert!(has_error(&editor), "{keys} がエラーにならない");
        assert_eq!(editor.mode(), Mode::Normal, "{keys}");
    }
}

/// 外側のグループ = [線 (96,96), 内側のグループ = [線 (96,112), 線 (96,128)]]
/// と、離れたところの線1本。カーソルは内側のグループの中。
fn nested() -> Editor {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0">
        <g>
          <path d="M96,96 L112,96"/>
          <g><path d="M96,112 L112,112"/><path d="M96,128 L112,128"/></g>
        </g>
        <path d="M96,304 L112,304"/>
      </g>
    </svg>"##;
    editor_from_svg(svg, 96.0, 112.0)
}

#[test]
fn 使わないカウントはエラーになり何も変えない() {
    // dd
    let mut editor = two_lines();
    feed(&mut editor, "3dd");
    assert_eq!(message(&editor), Some("count is not allowed with dd"));
    assert_eq!(editor.document.leaf_count(), 2);
    assert_eq!(editor.mode(), Mode::Normal);
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));

    // x
    let mut editor = two_lines();
    feed(&mut editor, "3x");
    assert_eq!(message(&editor), Some("count is not allowed with x"));
    assert_eq!(editor.document.leaf_count(), 2);

    // p — レジスタに控えていても貼らない
    let mut editor = two_lines();
    feed(&mut editor, "yy");
    assert!(editor.register.is_some());
    feed(&mut editor, "3p");
    assert_eq!(message(&editor), Some("count is not allowed with p"));
    assert_eq!(editor.document.leaf_count(), 2);

    // u — 履歴を戻さない
    let mut editor = two_lines();
    feed(&mut editor, "3u");
    assert_eq!(message(&editor), Some("count is not allowed with u"));
    assert_eq!(editor.document.leaf_count(), 2);
    assert!(editor.is_modified());

    // al
    let mut editor = two_lines();
    feed(&mut editor, "2dal");
    assert_eq!(message(&editor), Some("count is not allowed with dal"));
    assert_eq!(editor.document.leaf_count(), 2);

    // オペレータの後ろのカウント
    let mut editor = two_lines();
    feed(&mut editor, "d3$");
    assert_eq!(message(&editor), Some("count is not allowed with d$"));
    assert_eq!(editor.document.leaf_count(), 2);
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
}

#[test]
fn ビジュアルでも使わないカウントはエラーで選択を残す() {
    let mut editor = two_lines();
    feed(&mut editor, "v");
    let selection = editor.selection().to_vec();
    assert_eq!(selection.len(), 1);
    feed(&mut editor, "3d");
    assert_eq!(message(&editor), Some("count is not allowed with d"));
    assert_eq!(editor.document.leaf_count(), 2);
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection(), selection.as_slice());

    let mut editor = two_lines();
    feed(&mut editor, "v");
    let selection = editor.selection().to_vec();
    assert_eq!(selection.len(), 1);
    feed(&mut editor, "2al");
    assert_eq!(message(&editor), Some("count is not allowed with al"));
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection(), selection.as_slice());
}

#[test]
fn カウントを使う操作は今までどおり動く() {
    // 1dd
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "1dd");
    assert_eq!(editor.document.leaf_count(), 0);

    // 3>>
    let mut editor = Editor::default();
    for i in 0..4 {
        draw_line(&mut editor, 96.0, 96.0 + 16.0 * i as f64);
    }
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "3>>");
    let ys: Vec<f64> = editor.document.objects().map(|o| o.anchor().y).collect();
    assert_eq!(ys, vec![112.0, 128.0, 144.0, 96.0]);

    // 3@a
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qalq");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "3@a");
    assert_eq!(editor.cursor(), Point::new(120.0, 96.0));

    // d2ag
    let mut editor = nested();
    feed(&mut editor, "d2ag");
    assert_eq!(editor.document.leaf_count(), 1);
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().anchor(),
        Point::new(96.0, 304.0)
    );

    // 3zi
    let mut editor = Editor::default();
    feed(&mut editor, "3zi");
    assert!((editor.view.zoom() - 1.25_f64.powi(3)).abs() < 1e-9);

    // 10G
    let mut editor = editor_at(96.0, 304.0);
    feed(&mut editor, "10G");
    assert_eq!(editor.cursor(), Point::new(96.0, 80.0));

    // 3dw
    let mut editor = Editor::default();
    for i in 0..4 {
        draw_line(&mut editor, 96.0 + 200.0 * i as f64, 96.0);
    }
    editor.cursor = Point::new(0.0, 400.0);
    feed(&mut editor, "3dw");
    assert_eq!(editor.document.leaf_count(), 1);
    assert_eq!(editor.document.nth_leaf(0).unwrap().anchor().x, 696.0);
}
