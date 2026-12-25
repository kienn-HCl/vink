//! レイヤー (§4.4): `o`、`:layer` 系、表示とロック、`:set focus`、目的語 `al`。

use super::*;

fn named(list: &[(&str, usize)]) -> Vec<(String, usize)> {
    list.iter().map(|(n, c)| (n.to_string(), *c)).collect()
}

#[test]
fn oは今のレイヤーの上に新しいレイヤーを作ってそこへ描く() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space><Esc>");
    assert_eq!(editor.layer_label(), None, "1枚のうちは出さない");
    feed(&mut editor, "o");
    assert_eq!(editor.mode(), Mode::Draw);
    feed(&mut editor, "2j<Space><Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 1)]));
    assert_eq!(editor.layer_label().as_deref(), Some("layer1"));
    // 続けて描けば同じレイヤーへ。
    feed(&mut editor, "i2l<Space><Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 2)]));
    feed(&mut editor, ":layer<CR>");
    assert_eq!(message(&editor), Some("layers: 1 layer0  *2 layer1"));
}

#[test]
fn 何も描かずに抜ければレイヤーを作らない() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "o2l<Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 0)]));
    // 区切りをまたいで最初に確定したときに作る。
    feed(&mut editor, "o<CR>2l<Space><Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 0), ("layer1", 1)]));
}

#[test]
fn oのundoでレイヤーごと消え今のレイヤーが下へ戻る() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "o2l<Space><Esc>");
    feed(&mut editor, "u");
    assert_eq!(layers(&editor), named(&[("layer0", 0)]));
    assert_eq!(
        editor.document.active_layer(),
        editor.document.layers().next().unwrap().id
    );
    feed(&mut editor, "<C-r>");
    assert_eq!(layers(&editor), named(&[("layer0", 0), ("layer1", 1)]));
    assert_eq!(editor.layer_label().as_deref(), Some("layer1"));
}

#[test]
fn oの作図は区切りをまたいでもレイヤーごとundo一回で消える() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "o2l<Space><CR>2j<Space><Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 0), ("layer1", 2)]));
    feed(&mut editor, "u");
    assert_eq!(layers(&editor), named(&[("layer0", 0)]));
}

#[test]
fn layerで番号か名前で切り替える() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "o2l<Space><Esc>");
    feed(&mut editor, ":layer 1<CR>");
    assert_eq!(message(&editor), Some("layer: layer0"));
    feed(&mut editor, "i2j<Space><Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 1)]));
    feed(&mut editor, ":layer layer1<CR>yyp");
    assert_eq!(
        layers(&editor),
        named(&[("layer0", 1), ("layer1", 2)]),
        "貼るのも今のレイヤー"
    );
    feed(&mut editor, ":layer sky<CR>");
    assert_eq!(message(&editor), Some("no such layer: sky"));
    feed(&mut editor, ":layer 3<CR>");
    assert_eq!(message(&editor), Some("no such layer: 3"));
}

#[test]
fn 下のレイヤーからoを押すとすぐ上に挟まる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "o2l<Space><Esc>:layer 1<CR>o2j<Space><Esc>");
    assert_eq!(
        layers(&editor),
        named(&[("layer0", 0), ("layer2", 1), ("layer1", 1)])
    );
}

#[test]
fn 読み込んだ文書では最も上のレイヤーに描く() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="ground"><path d="M0,0 L8,0"/></g><g id="sky"/>
    </svg>"##;
    let mut editor = editor_from_svg(svg, 96.0, 96.0);
    assert_eq!(editor.layer_label().as_deref(), Some("sky"));
    // 切り替えはドキュメントを変えない (履歴に積まない)。
    feed(&mut editor, ":layer ground<CR>:layer 2<CR>");
    assert!(!editor.is_modified());
    feed(&mut editor, "i2l<Space><Esc>");
    assert_eq!(layers(&editor), named(&[("ground", 1), ("sky", 1)]));
    // 書き出しにレイヤーの名前が残る。
    let svg = crate::svg::to_svg(&editor.document);
    assert!(
        svg.contains("<g id=\"ground\">") && svg.contains("<g id=\"sky\">"),
        "{svg}"
    );
}

#[test]
fn 長い一覧は今のレイヤーのまわりだけを出す() {
    let mut editor = editor_at(96.0, 96.0);
    for _ in 0..20 {
        feed(&mut editor, "o2l<Space><Esc>");
    }
    feed(&mut editor, ":layer 10<CR>:layer<CR>");
    let text = message(&editor).unwrap().to_string();
    assert!(
        text.starts_with("layers: ...  ") && text.ends_with("  ..."),
        "{text}"
    );
    assert!(text.contains("*10 layer9"), "{text}");
    assert!(text.len() <= 80, "{text}");
}

/// 今のレイヤーにある葉の y の一覧 (下から)。
fn ys_in(editor: &Editor, index: usize) -> Vec<f64> {
    let layer = editor.document.layers().nth(index).unwrap().id;
    editor
        .document
        .leaves_in(layer)
        .map(|leaf| leaf.bounding_box().y0)
        .collect()
}

/// layer0 に y = 96 の線、layer1 に y = 160 の線。今のレイヤーは layer1、カーソルは
/// layer0 の線の始点。
fn two_layers() -> Editor {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space><Esc>");
    editor.cursor = Point::new(96.0, 160.0);
    feed(&mut editor, "o2l<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    editor
}

#[test]
fn focusのあいだはほかのレイヤーの図形を対象に取らない() {
    let mut editor = two_layers();
    feed(&mut editor, ":set focus<CR>");
    assert!(editor.focus);
    feed(&mut editor, "x");
    assert_eq!(message(&editor), Some("no object under the cursor"));
    assert_eq!(ys_in(&editor, 0), vec![96.0]);
    // 切ると元どおり効く。
    feed(&mut editor, ":set focus!<CR>x");
    assert!(!editor.focus);
    assert_eq!(ys_in(&editor, 0), Vec::<f64>::new());
}

#[test]
fn focusのあいだも移動はほかのレイヤーに止まる() {
    let mut editor = two_layers();
    editor.cursor = Point::new(0.0, 0.0);
    feed(&mut editor, ":set focus<CR>w");
    assert_eq!(editor.cursor, Point::new(96.0, 96.0));
    feed(&mut editor, "w");
    assert_eq!(editor.cursor, Point::new(96.0, 160.0));
}

#[test]
fn focusのあいだは重なっていても今のレイヤーの図形を採る() {
    let mut editor = two_layers();
    // layer1 の線を layer0 の線に重ねてから、今のレイヤーを下の layer0 へ。
    editor.cursor = Point::new(96.0, 160.0);
    feed(&mut editor, "m8k<Esc>:layer 1<CR>:set focus<CR>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "x");
    assert_eq!(ys_in(&editor, 0), Vec::<f64>::new());
    assert_eq!(ys_in(&editor, 1), vec![96.0]);
}

#[test]
fn focusのあいだはビジュアルの選択も今のレイヤーに限る() {
    let mut editor = two_layers();
    feed(&mut editor, ":set focus<CR>v8jd");
    assert_eq!(ys_in(&editor, 0), vec![96.0]);
    assert_eq!(ys_in(&editor, 1), Vec::<f64>::new());
    feed(&mut editor, "u");
    // 矩形選択も同じ。
    editor.cursor = Point::new(80.0, 80.0);
    feed(&mut editor, "<C-v>6l12jd");
    assert_eq!(ys_in(&editor, 0), vec![96.0]);
    assert_eq!(ys_in(&editor, 1), Vec::<f64>::new());
}

#[test]
fn focusを入れる前に選んだものもほかのレイヤーの分は落とす() {
    let mut editor = two_layers();
    feed(&mut editor, "v8j<Esc>:set focus<CR>gvd");
    assert_eq!(ys_in(&editor, 0), vec![96.0]);
    assert_eq!(ys_in(&editor, 1), Vec::<f64>::new());
}

fn active_name(editor: &Editor) -> String {
    let active = editor.document.active_layer();
    editor
        .document
        .layer_state(active)
        .and_then(|state| state.name)
        .unwrap_or_default()
}

#[test]
fn tolayerはカーソル直下を別のレイヤーのいちばん上へ移す() {
    let mut editor = two_layers();
    feed(&mut editor, ":tolayer 2<CR>");
    assert_eq!(message(&editor), Some("1 object moved to layer layer1"));
    assert_eq!(layers(&editor), named(&[("layer0", 0), ("layer1", 2)]));
    // いちばん上に入り、画面の位置は変わらない。
    let top = editor.document.leaves().last().unwrap();
    assert_eq!(top.bounding_box().y0, 96.0);
    // 移した先に入っているものは動かさない。
    feed(&mut editor, ":tolayer layer1<CR>");
    assert_eq!(message(&editor), Some("already on layer layer1"));
    // undo 1回で戻る。
    feed(&mut editor, "u");
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 1)]));
    feed(&mut editor, ":tolayer sky<CR>");
    assert_eq!(message(&editor), Some("no such layer: sky"));
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 1)]));
}

#[test]
fn tolayerはビジュアルの選択を移しドットで繰り返せる() {
    let mut editor = two_layers();
    // layer1 にもう1本 (y = 224)。
    editor.cursor = Point::new(96.0, 224.0);
    feed(&mut editor, "i2l<Space><Esc>");
    editor.cursor = Point::new(96.0, 160.0);
    feed(&mut editor, "v8j:tolayer 1<CR>");
    assert_eq!(editor.mode(), Mode::Normal);
    assert_eq!(layers(&editor), named(&[("layer0", 3), ("layer1", 0)]));
    // 移したものどうしの前後関係は保つ。
    let ys: Vec<f64> = editor
        .document
        .leaves()
        .map(|leaf| leaf.bounding_box().y0)
        .collect();
    assert_eq!(ys, vec![96.0, 160.0, 224.0]);

    let mut editor = two_layers();
    editor.cursor = Point::new(96.0, 224.0);
    feed(&mut editor, "i2l<Space><Esc>:layer 1<CR>");
    editor.cursor = Point::new(96.0, 160.0);
    feed(&mut editor, ":tolayer 1<CR>");
    editor.cursor = Point::new(96.0, 224.0);
    feed(&mut editor, ".");
    assert_eq!(layers(&editor), named(&[("layer0", 3), ("layer1", 0)]));
}

#[test]
fn tolayerは行き先のレイヤーの変換の内側へ移し直す() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="a"><g><path d="M96,96 L112,96"/></g></g><g id="b" transform="translate(100 0)"/>
    </svg>"##;
    let mut editor = editor_from_svg(svg, 96.0, 96.0);
    feed(&mut editor, ":tolayer b<CR>");
    assert_eq!(layers(&editor), named(&[("a", 0), ("b", 1)]));
    let leaf = editor.document.leaves().next().unwrap();
    assert_eq!(leaf.bounding_box().x0, 96.0, "画面の位置はそのまま");
    // 空になったグループは消え、レイヤーは残る。
    let a = editor.document.layers().next().unwrap();
    assert!(a.children.is_empty());
}

#[test]
fn layermoveで今のレイヤーを並べ替える() {
    let mut editor = two_layers();
    feed(&mut editor, "o2l<Space><Esc>");
    assert_eq!(active_name(&editor), "layer2");
    feed(&mut editor, ":layermove 1<CR>");
    assert_eq!(message(&editor), Some("layer moved to 1"));
    let names: Vec<String> = layers(&editor).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["layer2", "layer0", "layer1"]);
    assert_eq!(
        active_name(&editor),
        "layer2",
        "今のレイヤーは動かしたもののまま"
    );
    feed(&mut editor, ":layermove +1<CR>");
    let names: Vec<String> = layers(&editor).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["layer0", "layer2", "layer1"]);
    // 端を越えたら端で止まる。
    feed(&mut editor, ":layermove +9<CR>");
    let names: Vec<String> = layers(&editor).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["layer0", "layer1", "layer2"]);
    feed(&mut editor, ":layermove +1<CR>");
    assert_eq!(message(&editor), Some("layer not moved"));
    feed(&mut editor, ":layermove x<CR>");
    assert_eq!(message(&editor), Some("bad argument: x"));
    // undo で並びが戻る。
    feed(&mut editor, "uu");
    let names: Vec<String> = layers(&editor).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["layer2", "layer0", "layer1"]);
}

#[test]
fn layernameで今のレイヤーの名前を変える() {
    let mut editor = two_layers();
    feed(&mut editor, ":layername sky<CR>");
    assert_eq!(active_name(&editor), "sky");
    assert!(editor.is_modified());
    assert!(crate::svg::to_svg(&editor.document).contains("<g id=\"sky\">"));
    for (name, error) in [
        ("layer0", "layer name already used: layer0"),
        ("12", "layer name must not be a number"),
        ("blue sky", "layer name must not contain spaces"),
    ] {
        feed(&mut editor, &format!(":layername {name}<CR>"));
        assert_eq!(message(&editor), Some(error));
        assert_eq!(active_name(&editor), "sky");
    }
    feed(&mut editor, ":layer sky<CR>");
    assert_eq!(message(&editor), Some("layer: sky"));
    feed(&mut editor, "u");
    assert_eq!(active_name(&editor), "layer1");
}

#[test]
fn layerdeleteでレイヤーを中身ごと消す() {
    let mut editor = two_layers();
    feed(&mut editor, ":layerdelete<CR>");
    assert_eq!(message(&editor), Some("layer deleted: layer1"));
    assert_eq!(layers(&editor), named(&[("layer0", 1)]));
    assert_eq!(active_name(&editor), "layer0", "下のレイヤーへ移る");
    feed(&mut editor, ":layerdelete<CR>");
    assert_eq!(message(&editor), Some("cannot delete the last layer"));
    feed(&mut editor, "u");
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 1)]));
    // 番号で今のレイヤー以外も消せる。今のレイヤーはそのまま。
    feed(&mut editor, ":layer 2<CR>:layerdelete 1<CR>");
    assert_eq!(layers(&editor), named(&[("layer1", 1)]));
    assert_eq!(active_name(&editor), "layer1");
}

#[test]
fn 隠したレイヤーは描かず指せず描き込めない() {
    let mut editor = two_layers();
    feed(&mut editor, ":layerhide<CR>");
    assert_eq!(message(&editor), Some("layer layer1: hidden"));
    assert_eq!(editor.layer_label().as_deref(), Some("layer1 (hidden)"));
    assert_eq!(
        editor.visible_leaves().count(),
        1,
        "隠したレイヤーは描かない"
    );
    // モーションもカーソル直下も届かない。
    editor.cursor = Point::new(96.0, 160.0);
    feed(&mut editor, "x");
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 1)]));
    feed(&mut editor, "gg0ww");
    assert_eq!(
        editor.cursor,
        Point::new(96.0, 96.0),
        "layer0 の線にだけ止まる"
    );
    // 今のレイヤーが隠れていれば描き始められない。
    feed(&mut editor, "i");
    assert_eq!(message(&editor), Some("layer is hidden: layer1"));
    assert_eq!(editor.mode(), Mode::Normal);
    feed(&mut editor, ":layerhide 2<CR>");
    assert_eq!(message(&editor), Some("layer layer1 is already hidden"));
    feed(&mut editor, ":layershow<CR>");
    assert_eq!(editor.visible_leaves().count(), 2);
    // どちらも undo で戻る。
    feed(&mut editor, "u");
    assert_eq!(editor.visible_leaves().count(), 1);
    feed(&mut editor, "u");
    assert_eq!(editor.visible_leaves().count(), 2);
}

#[test]
fn ロックしたレイヤーは描くが指せず描き込めない() {
    let mut editor = two_layers();
    feed(&mut editor, ":layerlock 1<CR>");
    assert_eq!(message(&editor), Some("layer layer0: locked"));
    assert_eq!(editor.visible_leaves().count(), 2, "ロックしても描く");
    // カーソル直下の layer0 の線は消せない。
    feed(&mut editor, "x");
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 1)]));
    // 貼り込み先が今のレイヤーならロックは関係ない。
    feed(&mut editor, ":layer<CR>");
    assert_eq!(
        message(&editor),
        Some("layers: 1 layer0 (locked)  *2 layer1")
    );
    feed(&mut editor, ":layer 1<CR>");
    assert_eq!(message(&editor), Some("layer: layer0 (locked)"));
    for keys in ["i", "t", ":text a<CR>"] {
        feed(&mut editor, keys);
        assert_eq!(message(&editor), Some("layer is locked: layer0"), "{keys}");
        assert_eq!(editor.mode(), Mode::Normal, "{keys}");
    }
    // ロックしたレイヤーへは移せない。
    editor.cursor = Point::new(96.0, 160.0);
    feed(&mut editor, ":tolayer 1<CR>");
    assert_eq!(message(&editor), Some("layer is locked: layer0"));
    feed(&mut editor, ":layerunlock 1<CR>:tolayer 1<CR>");
    assert_eq!(layers(&editor), named(&[("layer0", 2), ("layer1", 0)]));
}

#[test]
fn 今のレイヤーが使えなければパスへのaもiと同じく断る() {
    // R や Enter の先は今のレイヤーへ入るので、別のレイヤーのパスでも入らない。
    for (command, expected) in [
        (":layerlock<CR>", "layer is locked: layer1"),
        (":layerhide<CR>", "layer is hidden: layer1"),
    ] {
        let mut editor = two_layers();
        feed(&mut editor, command);
        feed(&mut editor, "a");
        assert_eq!(message(&editor), Some(expected), "{command}");
        assert_eq!(editor.mode(), Mode::Normal, "{command}");
        feed(&mut editor, "R2l2j<Space><Esc>");
        assert_eq!(
            layers(&editor),
            named(&[("layer0", 1), ("layer1", 1)]),
            "{command}"
        );
    }
    // 使えるレイヤーへ移れば描き足せる。
    let mut editor = two_layers();
    feed(&mut editor, ":layerlock<CR>:layer 1<CR>a");
    assert_eq!(editor.mode(), Mode::Draw);
    feed(&mut editor, "2j<Space><Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 1), ("layer1", 1)]));
}

#[test]
fn 今のレイヤーが使えなくても文字のaとパスのcは元の居場所で効く() {
    let mut editor = two_layers();
    // layer0 に文字を置いてから、今のレイヤー (layer1) をロックする。
    editor.cursor = Point::new(200.0, 120.0);
    feed(
        &mut editor,
        ":layer 1<CR>:text ab<CR>:layer 2<CR>:layerlock<CR>",
    );
    editor.cursor = Point::new(204.0, 116.0);
    feed(&mut editor, "a");
    assert_eq!(editor.mode(), Mode::Text);
    feed(&mut editor, "c<Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 2), ("layer1", 1)]));
    // c は消した図形の居場所へ描き直す。
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "cc3j<Space><Esc>");
    assert_eq!(layers(&editor), named(&[("layer0", 2), ("layer1", 1)]));
}

#[test]
fn 表示とロックはsvgに残り読み直しても戻る() {
    let mut editor = two_layers();
    feed(&mut editor, ":layerhide 1<CR>:layerlock 2<CR>");
    let svg = crate::svg::to_svg(&editor.document);
    assert!(svg.contains("xmlns:sodipodi="), "{svg}");
    assert!(svg.contains("<g id=\"layer0\" display=\"none\">"), "{svg}");
    assert!(
        svg.contains("<g id=\"layer1\" sodipodi:insensitive=\"true\">"),
        "{svg}"
    );
    let read = crate::svg::from_svg(&svg).unwrap();
    let flags: Vec<(bool, bool)> = read
        .layers()
        .map(|layer| (layer.hidden, layer.locked))
        .collect();
    assert_eq!(flags, [(true, false), (false, true)]);
    // ロックが無ければ名前空間も書かない。
    let plain = crate::svg::to_svg(&two_layers().document);
    assert!(!plain.contains("sodipodi"), "{plain}");
    // Inkscape のように style で隠したものも読む。
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60">
      <g id="a" style="display:none"/><g id="b" style="display:inline"/>
    </svg>"##;
    let read = crate::svg::from_svg(svg).unwrap();
    let hidden: Vec<bool> = read.layers().map(|layer| layer.hidden).collect();
    assert_eq!(hidden, [true, false]);
}

fn leaf_ys(editor: &Editor) -> Vec<f64> {
    editor
        .document
        .leaves()
        .map(|leaf| leaf.bounding_box().y0)
        .collect()
}

/// layer0 = グループ [線 (96,96), 線 (96,112)] と 線 (96,128)、
/// layer1 = 線 (96,304) と 線 (96,320)。今のレイヤーはいちばん上の layer1、
/// カーソルは layer0 の線の始点。
fn layer_with_group() -> Editor {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0">
        <g><path d="M96,96 L112,96"/><path d="M96,112 L112,112"/></g>
        <path d="M96,128 L112,128"/>
      </g>
      <g id="layer1">
        <path d="M96,304 L112,304"/>
        <path d="M96,320 L112,320"/>
      </g>
    </svg>"##;
    editor_from_svg(svg, 96.0, 112.0)
}

#[test]
fn dalはレイヤーの葉を消すがレイヤーは残す() {
    let mut editor = layer_with_group();
    feed(&mut editor, "dal");
    // layer0 の葉 (96, 112, 128) が消え、layer1 はそのまま。グループも空なので消える。
    assert_eq!(leaf_ys(&editor), vec![304.0, 320.0]);
    // レイヤーの箱は指さない (§4.1)。削除は `:` コマンドのまま。
    assert_eq!(editor.document.layers().count(), 2);
    let bottom = editor.document.layers().next().unwrap().id;
    assert_eq!(editor.document.leaves_in(bottom).count(), 0);
    // undo で1回で戻る。
    feed(&mut editor, "u");
    assert_eq!(leaf_ys(&editor), vec![96.0, 112.0, 128.0, 304.0, 320.0]);
}

#[test]
fn alは今のレイヤーではなくカーソル直下のレイヤーを指す() {
    // 今のレイヤーは layer1 だが、カーソルが layer0 の上にあるので layer0 が対象。
    let mut editor = layer_with_group();
    assert_eq!(
        editor.document.active_layer(),
        editor.document.layers().nth(1).unwrap().id
    );
    feed(&mut editor, "yal");
    assert_eq!(message(&editor), Some("yanked 3 object(s)"));
    editor.cursor = Point::new(96.0, 400.0);
    feed(&mut editor, "p");
    // 貼るのは今のレイヤー (layer1) へ。3本とも (96,112) からの相対配置で着く。
    assert_eq!(
        leaf_ys(&editor),
        vec![96.0, 112.0, 128.0, 304.0, 320.0, 384.0, 400.0, 416.0]
    );
}

#[test]
fn alの重なり順は同じ親の中で動く() {
    // レイヤーの直下が [線128, グループ] の順。`>al` は葉をまとめて動かすので、
    // 葉どうしの前後は変わらず、線128だけがグループの上へ越せる。
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0">
        <path d="M96,128 L112,128"/>
        <g><path d="M96,96 L112,96"/><path d="M96,112 L112,112"/></g>
      </g>
    </svg>"##;
    let mut editor = editor_from_svg(svg, 96.0, 96.0);
    assert_eq!(leaf_ys(&editor), vec![128.0, 96.0, 112.0]);
    feed(&mut editor, ">al");
    assert_eq!(leaf_ys(&editor), vec![96.0, 112.0, 128.0]);
    // 逆向き (`<al`) は元の並びへ戻す。
    feed(&mut editor, "<lt>al");
    assert_eq!(leaf_ys(&editor), vec![128.0, 96.0, 112.0]);
    // 葉どうしは追い越さないので、これ以上は動かない。
    feed(&mut editor, "<lt>al");
    assert_eq!(message(&editor), Some("already at the back"));
    assert_eq!(leaf_ys(&editor), vec![128.0, 96.0, 112.0]);
}

#[test]
fn alのカウントはエラーになる() {
    let mut editor = layer_with_group();
    let before = leaf_ys(&editor);
    feed(&mut editor, "d2al");
    assert_eq!(message(&editor), Some("count is not allowed with dal"));
    assert_eq!(leaf_ys(&editor), before, "何も変えていない");
    // 前置でも同じ。
    feed(&mut editor, "2dal");
    assert_eq!(message(&editor), Some("count is not allowed with dal"));
    assert_eq!(leaf_ys(&editor), before);
    // ビジュアルでも。
    feed(&mut editor, "v2al");
    assert_eq!(message(&editor), Some("count is not allowed with al"));
    assert_eq!(editor.mode(), Mode::Visual, "ビジュアルのまま残る");
    assert_eq!(editor.selection().len(), 1, "選択も変えない");
}

#[test]
fn カーソル直下に何も無ければalはエラー() {
    let mut editor = layer_with_group();
    editor.cursor = Point::new(400.0, 400.0);
    feed(&mut editor, "dal");
    assert_eq!(message(&editor), Some("no object under the cursor"));
    assert_eq!(leaf_ys(&editor).len(), 5);
    feed(&mut editor, "val");
    assert_eq!(message(&editor), Some("no object under the cursor"));
    assert_eq!(editor.mode(), Mode::Visual);
    assert!(editor.selection().is_empty(), "選択は変えない");
}

#[test]
fn ビジュアルのalはレイヤーの葉すべてに置き換える() {
    let mut editor = layer_with_group();
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v");
    assert_eq!(editor.selection().len(), 1);
    feed(&mut editor, "al");
    assert_eq!(editor.selection().len(), 3, "グループの中の葉も入る");
    assert_eq!(editor.mode(), Mode::Visual);
    // 置き換えた選択にそのままオペレータが効く。
    feed(&mut editor, "d");
    assert_eq!(leaf_ys(&editor), vec![304.0, 320.0]);
}

#[test]
fn focusのあいだは今のレイヤーの外をalで指さない() {
    let mut editor = layer_with_group();
    feed(&mut editor, ":set focus<CR>");
    // 今のレイヤーは layer1。カーソルは layer0 の上なので見つからない。
    feed(&mut editor, "dal");
    assert_eq!(message(&editor), Some("no object under the cursor"));
    assert_eq!(leaf_ys(&editor).len(), 5);
    // 今のレイヤーの上なら、そのレイヤーの葉すべてを指す。
    editor.cursor = Point::new(96.0, 304.0);
    feed(&mut editor, "dal");
    assert_eq!(leaf_ys(&editor), vec![96.0, 112.0, 128.0]);
}

#[test]
fn 隠したレイヤーの上ではalはエラー() {
    let mut editor = layer_with_group();
    feed(&mut editor, ":layerhide 1<CR>");
    feed(&mut editor, "dal");
    assert_eq!(message(&editor), Some("no object under the cursor"));
    let bottom = editor.document.layers().next().unwrap().id;
    assert_eq!(editor.document.leaves_in(bottom).count(), 3, "消えていない");
}

#[test]
fn calは対象が1つでなければエラー() {
    let mut editor = layer_with_group();
    feed(&mut editor, "cal");
    assert_eq!(
        message(&editor),
        Some("c works on a single path, shape or text")
    );
    assert_eq!(leaf_ys(&editor).len(), 5);
    // 葉が1つだけのレイヤーなら、消して描き直しに入る。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "cal");
    assert_eq!(editor.mode(), Mode::Draw);
    // 何も描かずに抜ければ文字・図形は消えたまま。
    feed(&mut editor, "<Esc>");
    assert_eq!(editor.document.leaf_count(), 0);
}
