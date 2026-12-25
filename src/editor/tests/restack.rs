//! 重なり順のオペレータ `>` `<` (§4.1)。

use super::*;

/// 縦に並べた矩形の入ったレイヤー。
fn layer_of(editor: &mut Editor, name: &str, ys: &[f64]) -> Group {
    let mut layer = editor.document.new_layer(name);
    for &y in ys {
        let shape = Shape::rect(Rect::new(96.0, y, 160.0, y + 32.0));
        layer.push(editor.document.new_object(shape, Style::default()));
    }
    layer
}

/// z順に並べた、作った順の番号 (0, 1, …)。
///
/// ID はレイヤーも同じ通し番号から取るので、作った順はオブジェクトの ID の大小で決める。
/// ここのテストはオブジェクトを消さないので、今あるものの中での順位がそのまま作った順になる。
fn order(editor: &Editor) -> Vec<usize> {
    let mut created: Vec<ObjectId> = editor.document.objects().map(|o| o.id).collect();
    created.sort_unstable();
    editor
        .document
        .objects()
        .map(|o| created.binary_search(&o.id).unwrap())
        .collect()
}

#[test]
fn 二つ重ねるとカーソル直下を1つ前と後ろへ動かす() {
    let mut editor = editor_with_rects(4);
    on(&mut editor, 1);
    feed(&mut editor, ">>");
    assert_eq!(order(&editor), vec![0, 2, 1, 3]);
    feed(&mut editor, "<lt><lt><lt><lt>");
    assert_eq!(order(&editor), vec![1, 0, 2, 3]);
}

#[test]
fn カウントで段数を指定して端で止まる() {
    let mut editor = editor_with_rects(5);
    on(&mut editor, 0);
    feed(&mut editor, "3>>");
    assert_eq!(order(&editor), vec![1, 2, 3, 0, 4]);
    feed(&mut editor, "9>>");
    assert_eq!(order(&editor), vec![1, 2, 3, 4, 0], "前面で止まる");
    feed(&mut editor, "2<lt><lt>");
    assert_eq!(order(&editor), vec![1, 2, 0, 3, 4]);
    feed(&mut editor, "99<lt><lt>");
    assert_eq!(order(&editor), vec![0, 1, 2, 3, 4], "背面で止まる");
}

#[test]
fn undoで元の並びへ戻りredoでやり直す() {
    let mut editor = editor_with_rects(4);
    on(&mut editor, 0);
    feed(&mut editor, "2>>");
    assert_eq!(order(&editor), vec![1, 2, 0, 3]);
    assert!(editor.is_modified());
    feed(&mut editor, "u");
    assert_eq!(order(&editor), vec![0, 1, 2, 3]);
    assert!(!editor.is_modified());
    feed(&mut editor, "<C-r>");
    assert_eq!(order(&editor), vec![1, 2, 0, 3]);
}

#[test]
fn 端にいて動かなければ履歴に積まない() {
    let mut editor = editor_with_rects(3);
    on(&mut editor, 2);
    feed(&mut editor, ">>");
    assert_eq!(order(&editor), vec![0, 1, 2]);
    let message = editor.message().expect("知らせが出る");
    assert!(!message.is_error, "エラーではない: {}", message.text);
    assert!(!editor.is_modified());
}

#[test]
fn 対象が無ければエラーで何も変えない() {
    let mut editor = editor_with_rects(3);
    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, ">>");
    assert!(has_error(&editor));
    assert_eq!(order(&editor), vec![0, 1, 2]);
}

#[test]
fn モーションを目的語に取ると通過したものを動かす() {
    // 0 から 1 へ飛ぶ線分が掠めるのは 0 と 1。どちらも1つ前へ出て、前後は保つ。
    let mut editor = editor_with_rects(4);
    on(&mut editor, 0);
    feed(&mut editor, ">w");
    assert_eq!(order(&editor), vec![2, 0, 1, 3]);
}

#[test]
fn ビジュアルから実行してもモーションと同じ結果になる() {
    // `>w` と `vw>` は同じ (§4.1 の通過ルール)。
    let mut editor = editor_with_rects(4);
    on(&mut editor, 0);
    feed(&mut editor, "vw>");
    assert_eq!(order(&editor), vec![2, 0, 1, 3]);
    assert_eq!(editor.mode(), Mode::Normal, "選択は消費される");

    // ビジュアルではカウントが段数になる
    let mut editor = editor_with_rects(5);
    on(&mut editor, 0);
    feed(&mut editor, "vw2>");
    assert_eq!(order(&editor), vec![2, 3, 0, 1, 4]);
}

#[test]
fn 複数の対象は互いを追い越さない() {
    // 1 と 3 を選んで前へ。3 は前面で止まり、1 はその手前まで進む。
    let mut editor = editor_with_rects(4);
    on(&mut editor, 1);
    feed(&mut editor, "vff5>");
    assert_eq!(order(&editor), vec![0, 2, 1, 3]);

    // 前面に詰まった2つは動かない
    let mut editor = editor_with_rects(4);
    on(&mut editor, 2);
    feed(&mut editor, "vw>");
    assert_eq!(order(&editor), vec![0, 1, 2, 3]);
    assert!(!editor.is_modified());
}

#[test]
fn ドットで別の図形に繰り返す() {
    let mut editor = editor_with_rects(4);
    on(&mut editor, 0);
    feed(&mut editor, "2>>");
    assert_eq!(order(&editor), vec![1, 2, 0, 3]);
    // 段数ごと繰り返す
    on(&mut editor, 1);
    feed(&mut editor, ".");
    assert_eq!(order(&editor), vec![2, 0, 1, 3]);
}

#[test]
fn 並び替えるとwの順序も変わる() {
    let mut editor = editor_with_rects(3);
    on(&mut editor, 0);
    feed(&mut editor, "2>>");
    // z順は 1, 2, 0。0 の上から `w` を押しても次は無く、`b` で 2 へ戻る。
    feed(&mut editor, "b");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0 + 160.0));
    feed(&mut editor, "b");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0 + 80.0));
}

#[test]
fn レイヤーはまたがない() {
    let mut editor = Editor::default();
    let lower = layer_of(&mut editor, "layer0", &[96.0, 176.0]);
    let upper = layer_of(&mut editor, "layer1", &[256.0, 336.0]);
    editor.document.replace_layers(vec![lower, upper]);
    // layer0 の前面にいる 1 は、layer1 の下には潜り込まない
    on(&mut editor, 1);
    feed(&mut editor, ">>");
    assert_eq!(order(&editor), vec![0, 1, 2, 3]);
    assert_eq!(editor.document.layers().next().unwrap().children.len(), 2);

    // レイヤーをまたいで選んでも (0 と、ヒントで 2)、それぞれのレイヤーの中で動く
    on(&mut editor, 0);
    feed(&mut editor, "vfd>");
    assert_eq!(order(&editor), vec![1, 0, 3, 2]);
    feed(&mut editor, "u");
    assert_eq!(order(&editor), vec![0, 1, 2, 3]);
}

#[test]
fn 書き出しのsvgの要素順に反映される() {
    let mut editor = editor_with_rects(3);
    on(&mut editor, 0);
    feed(&mut editor, "2>>");
    let svg = crate::svg::to_svg(&editor.document);
    let at = |y: &str| svg.find(&format!("y=\"{y}\"")).expect(y);
    assert!(at("176") < at("256") && at("256") < at("96"), "{svg}");

    let reread = crate::svg::from_svg(&svg).unwrap();
    let ys: Vec<f64> = reread.objects().map(|o| o.bounding_box().y0).collect();
    assert_eq!(ys, vec![176.0, 256.0, 96.0]);
}
