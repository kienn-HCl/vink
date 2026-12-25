//! ビジュアルモード (§4.3)、`gv`、名前つき選択。

use super::*;

#[test]
fn vで通過したオブジェクトが選択に積まれる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);

    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection().len(), 1, "押した時点で直下が入る");

    // 下へ抜けると2本目も通過する
    feed(&mut editor, "8j");
    assert_eq!(editor.selection().len(), 2);
}

#[test]
fn vの選択は戻っても解除されない() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v8j8k");
    assert_eq!(editor.selection().len(), 2, "積み上げ式なので減らない");
}

#[test]
fn ctrl_vは矩形に完全に含まれるものだけ選ぶ() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
    draw_line(&mut editor, 96.0, 160.0); // (96,160)-(112,160)

    // 1本目だけを完全に囲む矩形
    editor.cursor = Point::new(88.0, 88.0);
    feed(&mut editor, "<C-v>");
    feed(&mut editor, "4l2j");
    assert_eq!(editor.selection().len(), 1);

    // 矩形を広げると2本目も入る
    feed(&mut editor, "10j");
    assert_eq!(editor.selection().len(), 2);
}

#[test]
fn ctrl_vは一部だけかかったものを選ばない() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0); // 幅16の線
    // 線の左半分しか覆わない矩形
    editor.cursor = Point::new(88.0, 88.0);
    feed(&mut editor, "<C-v>");
    feed(&mut editor, "2l2j");
    assert_eq!(editor.selection().len(), 0, "はみ出していれば選ばない");
}

#[test]
fn ビジュアルモードのオペレータは即実行される() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);

    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v8jd");
    assert_eq!(editor.mode(), Mode::Normal, "実行後はノーマルへ戻る");
    assert_eq!(editor.document.leaf_count(), 0);
    assert!(editor.selection().is_empty());
}

#[test]
fn オペレータの実行で選択が消費される() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);

    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v8j");
    assert_eq!(editor.selection().len(), 2);

    // 変形を確定したあとも選択は残らない (復元は `gv`)
    feed(&mut editor, "m4l<CR>");
    assert!(editor.selection().is_empty());
    assert_eq!(anchors(&editor).len(), 2, "対象は2本とも動いている");
    assert_eq!(anchors(&editor)[0], Point::new(128.0, 96.0));
}

#[test]
fn escでビジュアルを抜けると選択が消える() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v<Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
    assert!(editor.selection().is_empty());
}

#[test]
fn ビジュアルからコロンで選択を保ってコマンドラインへ入る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v8j:");
    assert_eq!(editor.mode(), Mode::Command);
    assert_eq!(editor.selection().len(), 2, "入力中も選択は生きている");

    feed(&mut editor, "fill #ff0000<CR>");
    let red = Some(Color::from_rgb8(255, 0, 0));
    assert!(editor.document.objects().all(|o| o.style.fill == red));
    // 実行すると選択は消費されてノーマルへ戻る。gv で戻せる。
    assert_eq!(editor.mode(), Mode::Normal);
    assert!(editor.selection().is_empty());
    feed(&mut editor, "gv");
    assert_eq!(editor.selection().len(), 2);
}

#[test]
fn コマンドラインをescで抜けると選択を保ってビジュアルへ戻る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v:fi<Esc>");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection().len(), 1);

    // 空で Backspace を押して抜けても同じ
    feed(&mut editor, ":<BS>");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection().len(), 1);

    // ノーマルから入ったならノーマルへ戻る
    feed(&mut editor, "<Esc>:<Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn コマンドが失敗したら選択を保ってビジュアルへ戻る() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v:fill red<CR>");
    assert!(has_error(&editor));
    assert_eq!(editor.mode(), Mode::Visual, "打ち直せるように戻る");
    assert_eq!(editor.selection().len(), 1);
}

#[test]
fn 空の選択はカーソル直下に落ちない() {
    // 以前は何も囲まない `<C-v>` で `d` を押すと、カーソル直下が消えた。
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "<C-v>d");
    assert_eq!(editor.document.leaf_count(), 1, "消えない");
    assert!(has_error(&editor));
    assert_eq!(editor.mode(), Mode::Visual, "エラーなら何も変えない");

    for keys in ["m", "y", ":fill #ff0000<CR>", ":rotate 10<CR>"] {
        feed(&mut editor, &format!("<Esc><C-v>{keys}"));
        assert!(has_error(&editor), "{keys}");
        assert_eq!(editor.mode(), Mode::Visual, "{keys}");
        assert_eq!(editor.document.nth_leaf(0).unwrap().style, Style::default());
    }
}

#[test]
fn ヒント中も下のビジュアルは保たれる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 296.0, 304.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "vf");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection().len(), 1);
    feed(&mut editor, "<Esc>");
    assert_eq!(editor.mode(), Mode::Visual, "ESC はヒントだけを取り消す");
    assert_eq!(editor.selection().len(), 1);
}

#[test]
fn gvで直前の選択を戻す() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);

    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v8j");
    assert_eq!(editor.selection().len(), 2);

    // ESC で捨てた選択も戻せる
    feed(&mut editor, "<Esc>");
    assert!(editor.selection().is_empty());
    feed(&mut editor, "gv");
    assert_eq!(editor.selection().len(), 2);
    assert_eq!(editor.mode(), Mode::Visual);
}

#[test]
fn オペレータで消費した選択もgvで戻せる() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v8j");
    feed(&mut editor, "m4l<CR>");
    assert!(editor.selection().is_empty());

    feed(&mut editor, "gv");
    assert_eq!(editor.selection().len(), 2, "同じ2つが選び直される");
}

#[test]
fn 消えたオブジェクトはgvで戻らない() {
    let mut editor = Editor::default();
    draw_line(&mut editor, 96.0, 96.0);
    draw_line(&mut editor, 96.0, 160.0);
    editor.cursor = Point::new(96.0, 96.0);

    feed(&mut editor, "v8jd");
    assert_eq!(editor.document.leaf_count(), 0);
    feed(&mut editor, "gv");
    assert!(editor.selection().is_empty());
    assert!(has_error(&editor));
}

#[test]
fn 選択したことがなければgvはエラー() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "gv");
    assert!(has_error(&editor));
    assert_eq!(editor.mode(), Mode::Normal);
}

fn ids(editor: &Editor) -> Vec<ObjectId> {
    editor.document.leaves().map(|leaf| leaf.id()).collect()
}

/// y = 96, 128, 160 に3本の線。カーソルは (96,96)。
fn three_lines() -> Editor {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0">
        <path d="M96,96 L112,96"/><path d="M96,128 L112,128"/><path d="M96,160 L112,160"/>
      </g>
    </svg>"##;
    editor_from_svg(svg, 96.0, 96.0)
}

#[test]
fn 選択を名前つきの枠へ覚えて戻す() {
    let mut editor = three_lines();
    feed(&mut editor, "v4j");
    assert_eq!(editor.selection(), &ids(&editor)[..2]);
    feed(&mut editor, "\"a");
    assert_eq!(editor.mode(), Mode::Normal);
    assert_eq!(message(&editor), Some("stored selection \"a\""));
    // 選択が消えてから戻す。
    feed(&mut editor, "\"av");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection(), &ids(&editor)[..2]);
    assert!(editor.visual_rect().is_none(), "通過式 (Touch) で戻す");
    feed(&mut editor, "d");
    assert_eq!(ids(&editor).len(), 1);
}

#[test]
fn 枠は複数持てgvの枠とは別に残る() {
    let mut editor = three_lines();
    feed(&mut editor, "v4j\"a");
    // gv は消費した選択をそのまま戻す。
    feed(&mut editor, "gv");
    assert_eq!(editor.selection(), &ids(&editor)[..2]);
    feed(&mut editor, "<Esc>4jv\"b");
    assert_eq!(editor.mode(), Mode::Normal, "覚えるとノーマルへ戻る");
    feed(&mut editor, "gv");
    assert_eq!(
        editor.selection(),
        &ids(&editor)[2..],
        "gv は最後に消費した選択"
    );
    feed(&mut editor, "<Esc>\"av");
    assert_eq!(editor.selection(), &ids(&editor)[..2], "枠 a は残る");
    feed(&mut editor, "<Esc>\"bv");
    assert_eq!(editor.selection(), &ids(&editor)[2..], "枠 b も残る");
}

#[test]
fn 空の選択を覚えようとするとエラー() {
    let mut editor = three_lines();
    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "v");
    assert!(editor.selection().is_empty());
    feed(&mut editor, "\"a");
    assert_eq!(message(&editor), Some("nothing selected"));
    assert_eq!(editor.mode(), Mode::Visual, "ビジュアルのまま残る");
    // 枠は作られない。
    feed(&mut editor, "<Esc>\"av");
    assert_eq!(message(&editor), Some("no selection in \"a\""));
}

#[test]
fn 無い枠を戻すとエラー() {
    let mut editor = three_lines();
    feed(&mut editor, "\"zv");
    assert_eq!(message(&editor), Some("no selection in \"z\""));
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn 覚えたものが消えたらその分は戻さない() {
    let mut editor = three_lines();
    feed(&mut editor, "v4j\"a");
    // 1つ消す。
    editor.cursor = Point::new(96.0, 128.0);
    feed(&mut editor, "x");
    feed(&mut editor, "\"av");
    assert_eq!(editor.selection(), &ids(&editor)[..1], "消えた分は落とす");
    // 残りも消えればエラー。
    feed(&mut editor, "<Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "x");
    feed(&mut editor, "\"av");
    assert_eq!(message(&editor), Some("selection \"a\" is gone"));
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn 枠名の入力はescで取り消せる() {
    let mut editor = three_lines();
    feed(&mut editor, "\"");
    assert_eq!(editor.pending_display(), "\"");
    feed(&mut editor, "a");
    assert_eq!(editor.pending_display(), "\"a");
    feed(&mut editor, "<Esc>");
    assert_eq!(editor.pending_display(), "");
    // 取り消したあとは普通に動く。
    feed(&mut editor, "2j");
    assert_eq!(editor.cursor(), Point::new(96.0, 112.0));
    // 枠の直後 (v を待っている間) の esc も取り消しになる。
    feed(&mut editor, "\"a<Esc>");
    assert_eq!(editor.pending_display(), "");
    feed(&mut editor, "\"av");
    assert_eq!(message(&editor), Some("no selection in \"a\""));
    // ビジュアルでの枠名待ちも取り消せる。
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v4j\"");
    feed(&mut editor, "<Esc>");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection().len(), 2);
}

#[test]
fn 枠名は英数字1文字で次はvだけ() {
    let mut editor = three_lines();
    feed(&mut editor, "v4j\",");
    assert_eq!(message(&editor), Some("register must be a letter or digit"));
    assert_eq!(editor.mode(), Mode::Visual);
    feed(&mut editor, "<Esc>\"-");
    assert_eq!(message(&editor), Some("register must be a letter or digit"));
    // 枠名の次は `v` だけ。ほかのキーはエラー。
    feed(&mut editor, "v4j\"a<Esc>");
    feed(&mut editor, "\"ax");
    assert_eq!(message(&editor), Some("\"a\" must be followed by v"));
    assert_eq!(editor.mode(), Mode::Normal);
    // 数字も枠名になる (マクロのレジスタと同じ規則)。
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v4j\"1<Esc>\"1v");
    assert_eq!(editor.selection().len(), 2);
}

#[test]
fn focusのあいだは今のレイヤーの外を戻さない() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0"><path d="M96,96 L112,96"/></g>
      <g id="layer1"><path d="M96,304 L112,304"/></g>
    </svg>"##;
    let mut editor = editor_from_svg(svg, 88.0, 88.0);
    // 矩形選択で両方のレイヤーの線を囲んで覚える。
    feed(&mut editor, "<C-v>4l28j");
    assert_eq!(editor.selection().len(), 2);
    feed(&mut editor, "\"a");
    // 今のレイヤーは layer1 (読み込みで最も上が今のレイヤーになる)。
    feed(&mut editor, ":set focus<CR>");
    feed(&mut editor, "\"av");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(editor.selection().len(), 1, "layer1 の線だけ残る");
    let layer1 = editor.document.layers().nth(1).unwrap().id;
    let expected: Vec<ObjectId> = editor
        .document
        .leaves_in(layer1)
        .map(|leaf| leaf.id())
        .collect();
    assert_eq!(editor.selection(), expected.as_slice());
}

#[test]
fn 枠はドキュメントにも履歴にも入らない() {
    let mut editor = three_lines();
    feed(&mut editor, "v4j\"a");
    assert!(!editor.is_modified(), "履歴に積まないので未保存にならない");
    // undo しても枠は残る (履歴の外にある)。
    feed(&mut editor, "u");
    assert_eq!(message(&editor), Some("already at oldest change"));
    feed(&mut editor, "\"av");
    assert_eq!(editor.selection().len(), 2);
    // 保存した SVG にも出ない。
    let svg = crate::svg::to_svg(&editor.document);
    assert!(!svg.contains("selection"), "{svg}");
}

#[test]
fn 名前つき選択はマクロに録って再生できる() {
    let mut editor = three_lines();
    feed(&mut editor, "v4j\"a");
    // 録画しながら実行される: 枠を戻して2本消す。
    feed(&mut editor, "qz\"avdq");
    assert_eq!(ids(&editor).len(), 1);
    feed(&mut editor, "u");
    assert_eq!(ids(&editor).len(), 3);
    // 再生でも同じく枠を戻して消す。
    feed(&mut editor, "@z");
    assert_eq!(ids(&editor).len(), 1);
}
