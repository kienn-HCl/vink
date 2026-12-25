//! マクロ (§4.1)。

use super::*;

#[test]
fn マクロに打鍵を記録して再生する() {
    let mut editor = editor_at(96.0, 96.0);

    // 「右へ2グリッドの線を描いて、下へ4グリッド移る」を記録する
    feed(&mut editor, "qa");
    assert_eq!(editor.recording_register(), Some('a'));
    feed(&mut editor, "i2l<Space><Esc>4j");
    feed(&mut editor, "q");
    assert_eq!(editor.recording_register(), None);
    assert_eq!(editor.document.leaf_count(), 1);

    // 再生すると同じ形がもう1つできる。打鍵の再現なので、記録の終わりに
    // カーソルが動いていたぶんだけ次の figure がずれて並ぶ。
    assert_eq!(editor.cursor(), Point::new(112.0, 128.0));
    feed(&mut editor, "@a");
    assert_eq!(editor.document.leaf_count(), 2);
    assert_eq!(anchors(&editor)[1], Point::new(112.0, 128.0));
}

#[test]
fn カウント付きでマクロを繰り返せる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qa");
    feed(&mut editor, "i2l<Space><Esc>4j");
    feed(&mut editor, "q");

    feed(&mut editor, "3@a");
    assert_eq!(editor.document.leaf_count(), 4, "元の1つ + 3回ぶん");
    // 1回ごとに右へ2グリッド、下へ4グリッドずれて階段状に並ぶ
    assert_eq!(
        anchors(&editor),
        vec![
            Point::new(96.0, 96.0),
            Point::new(112.0, 128.0),
            Point::new(128.0, 160.0),
            Point::new(144.0, 192.0),
        ]
    );
}

#[test]
fn 録画したキーに終了のqは含まれない() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qa2lq");
    assert_eq!(editor.macros.registers[&'a'], Key::parse_seq("2l").unwrap());
}

#[test]
fn マクロ再生は全体で1つのundo単位になる() {
    // vim の実測に合わせる。手で打てば打鍵ごとに戻るが、@a の再生は丸ごと1つ (§3.1)。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qa");
    feed(&mut editor, "i2l<Space><Esc>4j");
    feed(&mut editor, "q");
    assert_eq!(editor.document.leaf_count(), 1);

    feed(&mut editor, "3@a");
    assert_eq!(editor.document.leaf_count(), 4);

    // `u` 一回で再生ぶん3つがまとめて戻る
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 1);
    // さらに戻すと記録中に描いた1本が消える
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 0);
}

#[test]
fn マクロのundoはredoで戻せる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qa");
    feed(&mut editor, "i2l<Space><Esc>4j");
    feed(&mut editor, "q");
    feed(&mut editor, "3@a");
    let after_play = anchors(&editor);

    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 1);
    feed(&mut editor, "<C-r>");
    assert_eq!(anchors(&editor), after_play, "再生ぶんがまとめて戻る");
}

#[test]
fn 編集を起こさないマクロは履歴に積まれない() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    // 移動だけのマクロ
    feed(&mut editor, "qa4lq");
    feed(&mut editor, "@a");

    // `u` は描いた線を戻す。空のマクロぶんで空振りしない
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 0);
}

#[test]
fn 入れ子のマクロも最外が1単位になる() {
    let mut editor = editor_at(96.0, 96.0);
    // b: 線を1本引いて右へ移る
    feed(&mut editor, "qb");
    feed(&mut editor, "i2l<Space><Esc>4l");
    feed(&mut editor, "q");
    // a: b を2回呼ぶ
    feed(&mut editor, "qa2@bq");
    assert_eq!(editor.document.leaf_count(), 3, "記録中に b が2回走る");

    feed(&mut editor, "@a");
    assert_eq!(editor.document.leaf_count(), 5);
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 3, "@a 全体が1回で戻る");
}

#[test]
fn 空のレジスタを再生するとエラーになる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "@z");
    assert!(has_error(&editor));
}

#[test]
fn レジスタ名にならない打鍵は弾く() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "q<Esc>");
    assert_eq!(editor.recording_register(), None);
    assert!(has_error(&editor));
}

#[test]
fn 自分を呼ぶマクロでも止まる() {
    // `@a` を含む `a` を作ると自己再帰になる。深さで止める。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qa");
    feed(&mut editor, "i2l<Space><Esc>@a");
    feed(&mut editor, "q");

    feed(&mut editor, "@a");
    // 止まっていること自体が確認したい点。深さの上限まで描かれる。
    assert!(editor.document.leaf_count() <= edit::MACRO_MAX_DEPTH as usize + 2);
    assert_eq!(editor.macros.depth, 0, "深さが戻っている");
}

#[test]
fn マクロはモード遷移ごと再現する() {
    let mut editor = editor_at(96.0, 96.0);
    // ドローモードへの出入りを含む記録
    feed(&mut editor, "qb");
    feed(&mut editor, "i2l<Space>2j<Space><Esc>");
    feed(&mut editor, "q");
    assert_eq!(editor.mode(), Mode::Normal);

    editor.cursor = Point::new(300.0, 300.0);
    feed(&mut editor, "@b");
    assert_eq!(editor.mode(), Mode::Normal, "再生後もノーマルに戻る");
    assert_eq!(editor.document.leaf_count(), 2);
    assert_eq!(anchors(&editor)[1], Point::new(300.0, 300.0));
}

#[test]
fn マクロの再生はエラーで止まる() {
    // vim と同じく、対象が尽きたところのエラーで再生が終わる。
    // 線は y=96, 120, 168。`x3j` を3回流すと、2回目の x (y=144) で対象が無く止まる。
    let mut editor = Editor::default();
    for y in [96.0, 120.0, 168.0] {
        editor.cursor = Point::new(96.0, y);
        feed(&mut editor, "i2l<Space><Esc>");
    }
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "qax3jq");
    assert_eq!(editor.document.leaf_count(), 2);

    feed(&mut editor, "3@a");
    assert!(has_error(&editor));
    assert_eq!(editor.document.leaf_count(), 1, "y=168 の線は残る");
    assert_eq!(editor.cursor(), Point::new(96.0, 144.0), "止まった位置");

    // 止まるまでの編集は1つの undo 単位
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaf_count(), 2);
}

#[test]
fn 入れ子のマクロのエラーは外側も止める() {
    let mut editor = Editor::default();
    for y in [96.0, 120.0, 168.0] {
        editor.cursor = Point::new(96.0, y);
        feed(&mut editor, "i2l<Space><Esc>");
    }
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "qax3jq");
    // b は a を呼んでから下へ動く。a が止まれば b の残りも流れない。
    editor
        .macros
        .registers
        .insert('b', Key::parse_seq("@a@a@a").unwrap());
    feed(&mut editor, "@b");
    assert!(has_error(&editor));
    assert_eq!(editor.document.leaf_count(), 1);
}

#[test]
fn マクロの中の3xで再生が止まる() {
    let mut editor = two_lines();
    // 3x はエラー、続く x は実行されない。
    editor
        .macros
        .registers
        .insert('a', Key::parse_seq("3xx").unwrap());
    feed(&mut editor, "@a");
    assert_eq!(message(&editor), Some("count is not allowed with x"));
    assert_eq!(editor.document.leaf_count(), 2, "後ろの x まで進まない");
}

#[test]
fn 録画は1qでも終わり半端な打鍵を残さない() {
    let mut editor = two_lines();
    feed(&mut editor, "qal1q");
    assert_eq!(editor.recording_register(), None);
    assert_eq!(editor.macros.registers[&'a'], Key::parse_seq("l").unwrap());
}

#[test]
fn 録画中のレジスタ名のqは記録する() {
    let mut editor = two_lines();
    feed(&mut editor, "qqlq");
    feed(&mut editor, "qa@qq");
    assert_eq!(editor.recording_register(), None);
    assert_eq!(editor.macros.registers[&'a'], Key::parse_seq("@q").unwrap());
}

#[test]
fn 録画中の3qはqも記録して記録を続ける() {
    let mut editor = two_lines();
    feed(&mut editor, "qa");
    feed(&mut editor, "3q");
    assert_eq!(message(&editor), Some("count is not allowed with q"));
    assert_eq!(editor.recording_register(), Some('a'), "録画は続く");
    assert_eq!(editor.macros.buffer, Key::parse_seq("3q").unwrap());
    feed(&mut editor, "q");
    assert_eq!(editor.recording_register(), None);
    assert_eq!(editor.macros.registers[&'a'], Key::parse_seq("3q").unwrap());
    // 再生しても半端なカウントにならず、同じエラーで止まる。
    feed(&mut editor, "@a");
    assert_eq!(message(&editor), Some("count is not allowed with q"));
    assert_eq!(editor.document.leaf_count(), 2);
}
