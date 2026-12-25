//! 位置を動かすモーション (§4.1): `hjkl`、端、`{N}G` `{N}|`、ジャンプリスト。どのモードでも同じに動くこと。

use super::*;

#[test]
fn hjklはグリッド単位で動く() {
    let mut editor = editor_at(80.0, 80.0);
    editor.run(Action::Move(Motion::Right(1))).unwrap();
    assert_eq!(editor.cursor(), Point::new(88.0, 80.0));
    editor.run(Action::Move(Motion::Down(1))).unwrap();
    assert_eq!(editor.cursor(), Point::new(88.0, 88.0));
    editor.run(Action::Move(Motion::Left(1))).unwrap();
    editor.run(Action::Move(Motion::Up(1))).unwrap();
    assert_eq!(editor.cursor(), Point::new(80.0, 80.0));
}

#[test]
fn カウントはグリッドの倍数移動になる() {
    let mut editor = editor_at(80.0, 80.0);
    editor.run(Action::Move(Motion::Down(10))).unwrap();
    assert_eq!(editor.cursor(), Point::new(80.0, 160.0));
}

#[test]
fn カーソルはキャンバス内に留まる() {
    let mut editor = editor_at(8.0, 8.0);
    editor.run(Action::Move(Motion::Up(100))).unwrap();
    editor.run(Action::Move(Motion::Left(100))).unwrap();
    assert_eq!(editor.cursor(), Point::ZERO);

    editor.run(Action::Move(Motion::Down(10_000))).unwrap();
    editor.run(Action::Move(Motion::Right(10_000))).unwrap();
    assert_eq!(editor.cursor(), Point::new(800.0, 600.0));
}

#[test]
fn 端に寄せてもグリッド交点から外れない() {
    let mut editor = Editor::default();
    editor.document.canvas = Size::new(805.0, 605.0);
    editor.run(Action::Move(Motion::LineEnd)).unwrap();
    assert_eq!(editor.cursor().x, 800.0);
    editor.run(Action::Move(Motion::ColumnEnd)).unwrap();
    assert_eq!(editor.cursor().y, 600.0);
}

#[test]
fn 行の端は_y_を保つ() {
    let mut editor = editor_at(80.0, 80.0);
    editor.run(Action::Move(Motion::LineEnd)).unwrap();
    assert_eq!(editor.cursor(), Point::new(800.0, 80.0));
    editor.run(Action::Move(Motion::LineStart)).unwrap();
    assert_eq!(editor.cursor(), Point::new(0.0, 80.0));
}

#[test]
fn 列の端は_x_を保つ() {
    let mut editor = editor_at(80.0, 80.0);
    editor.run(Action::Move(Motion::ColumnEnd)).unwrap();
    assert_eq!(editor.cursor(), Point::new(80.0, 600.0));
    editor.run(Action::Move(Motion::ColumnStart)).unwrap();
    assert_eq!(editor.cursor(), Point::new(80.0, 0.0));
}

#[test]
fn 端の組み合わせでキャンバスの角に届く() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "gg0");
    assert_eq!(editor.cursor(), Point::ZERO);
    feed(&mut editor, "G$");
    assert_eq!(editor.cursor(), Point::new(800.0, 600.0));
}

#[test]
fn 初期カーソルはグリッド交点にある() {
    let editor = Editor::default();
    let c = editor.cursor();
    assert_eq!(c.x % DEFAULT_GRID, 0.0);
    assert_eq!(c.y % DEFAULT_GRID, 0.0);
}

/// 端へ飛ぶモーションを1つ打つたびに、飛ぶ前の位置が積まれる。
#[test]
fn 大きく飛んだ位置へ戻れる() {
    let mut editor = Editor::default();
    feed(&mut editor, "gg");
    let top = editor.cursor();
    feed(&mut editor, "G");
    assert_ne!(editor.cursor(), top);
    feed(&mut editor, "<C-o>");
    assert_eq!(editor.cursor(), top, "<C-o> で飛ぶ前へ戻らない");
}

#[test]
fn 戻ったあと進める() {
    let mut editor = Editor::default();
    feed(&mut editor, "gg");
    feed(&mut editor, "G");
    let bottom = editor.cursor();
    feed(&mut editor, "<C-o>");
    feed(&mut editor, "<C-i>");
    assert_eq!(editor.cursor(), bottom, "<C-i> で戻れない");
}

#[test]
fn hjklは積まない() {
    let mut editor = Editor::default();
    feed(&mut editor, "gg");
    let top = editor.cursor();
    feed(&mut editor, "G");
    feed(&mut editor, "5l3k");
    feed(&mut editor, "<C-o>");
    assert_eq!(editor.cursor(), top, "hjkl が履歴に混ざっている");
}

#[test]
fn カウントでまとめて戻れる() {
    let mut editor = Editor::default();
    feed(&mut editor, "gg");
    let top = editor.cursor();
    feed(&mut editor, "G0$");
    feed(&mut editor, "3<C-o>");
    assert_eq!(editor.cursor(), top);
}

#[test]
fn 履歴の端では動かず知らせる() {
    let mut editor = Editor::default();
    let start = editor.cursor();
    feed(&mut editor, "<C-o>");
    assert_eq!(editor.cursor(), start);
    assert!(has_error(&editor));
    feed(&mut editor, "G");
    feed(&mut editor, "<C-i>");
    assert!(has_error(&editor), "先頭で <C-i> は空振りする");
}

#[test]
fn 戻ってから飛ぶと先の履歴は捨てられる() {
    let mut editor = Editor::default();
    feed(&mut editor, "gg");
    let top = editor.cursor();
    feed(&mut editor, "G");
    feed(&mut editor, "<C-o>");
    // ここから別の場所へ飛ぶと、`G` の位置は履歴から外れる。
    feed(&mut editor, "$");
    let branched = editor.cursor();
    feed(&mut editor, "<C-i>");
    assert_eq!(editor.cursor(), branched, "捨てたはずの先へ進んでしまった");
    feed(&mut editor, "<C-o>");
    assert_eq!(editor.cursor(), top);
}

#[test]
fn 履歴は上限で打ち切られる() {
    let mut editor = Editor::default();
    // 上限を超えて往復する。古いものから落ちるだけで、破綻はしない。
    for _ in 0..JUMP_LIST_LIMIT + 20 {
        feed(&mut editor, "gg");
        feed(&mut editor, "G");
    }
    assert!(editor.jumps.entries.len() <= JUMP_LIST_LIMIT);
    for _ in 0..JUMP_LIST_LIMIT + 20 {
        feed(&mut editor, "<C-o>");
    }
}

/// 回転させて代表点を格子から外した線を (96, 96) 付近に1本置く。
fn editor_with_offgrid_line() -> Editor {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i8l<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "R30l<Esc>");
    editor.cursor = Point::new(400.0, 304.0);
    editor
}

fn last_path(editor: &Editor) -> Vec<PathEl> {
    let object = editor.document.objects().last().unwrap();
    match &object.shape {
        Shape::Path(path) => path.elements().to_vec(),
        other => panic!("パスではない: {other:?}"),
    }
}

#[test]
fn ドローモードのwで飛んだ代表点に線が繋がる() {
    // 代表点が格子から外れていても、着地は丸めない (§3.2) ので端点にぴったり繋がる。
    let mut editor = editor_with_offgrid_line();
    let anchor = editor.document.objects().next().unwrap().anchor();
    assert_ne!(
        anchor.x % DEFAULT_GRID,
        0.0,
        "前提: 代表点が格子から外れている"
    );

    feed(&mut editor, "i");
    feed(&mut editor, "w");
    assert_eq!(editor.mode(), Mode::Draw);
    assert_eq!(editor.cursor(), anchor);
    feed(&mut editor, "<Space><Esc>");

    assert_eq!(
        last_path(&editor),
        vec![
            PathEl::MoveTo(Point::new(400.0, 304.0)),
            PathEl::LineTo(anchor),
        ]
    );
}

#[test]
fn ドローモードのbでも飛べる() {
    let mut editor = editor_with_offgrid_line();
    let anchor = editor.document.objects().next().unwrap().anchor();
    feed(&mut editor, "ib<Space><Esc>");
    assert_eq!(last_path(&editor).last(), Some(&PathEl::LineTo(anchor)));
}

#[test]
fn ドローモードで端へ飛ぶと候補が追従する() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i");
    for (keys, to) in [
        ("gg", Point::new(96.0, 0.0)),
        ("$", Point::new(800.0, 0.0)),
        ("G", Point::new(800.0, 600.0)),
        ("0", Point::new(0.0, 600.0)),
    ] {
        feed(&mut editor, keys);
        assert_eq!(editor.cursor(), to, "{keys}");
        assert_eq!(editor.mode(), Mode::Draw, "{keys}");
    }
    // 移動だけでは何も確定しない (§4.2)
    assert_eq!(editor.draw().unwrap().points, vec![Point::new(96.0, 96.0)]);
}

#[test]
fn ドローモードでズームしても作図は続く() {
    let mut editor = editor_at(96.0, 96.0);
    editor.set_view_area(DEFAULT_CANVAS, 1.0);
    feed(&mut editor, "i3l");
    feed(&mut editor, "2zi");
    assert!((editor.view.zoom() - 1.5625).abs() < 1e-9);
    feed(&mut editor, "zz");
    feed(&mut editor, "zo");
    assert!((editor.view.zoom() - 1.25).abs() < 1e-9);
    assert_eq!(editor.mode(), Mode::Draw);
    assert!(editor.message().is_none(), "ズームは黙って無視されない");
    feed(&mut editor, "<Space><Esc>");
    assert_eq!(
        last_path(&editor),
        vec![
            PathEl::MoveTo(Point::new(96.0, 96.0)),
            PathEl::LineTo(Point::new(120.0, 96.0)),
        ]
    );
}

#[test]
fn ドローモードでもジャンプリストを辿れる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "iG");
    assert_eq!(editor.cursor(), Point::new(96.0, 600.0));
    feed(&mut editor, "<C-o>");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
    feed(&mut editor, "<C-i>");
    assert_eq!(editor.cursor(), Point::new(96.0, 600.0));
    assert_eq!(editor.mode(), Mode::Draw);
}

#[test]
fn ドローモードの大文字は図形の種類のまま() {
    // 共通の表は `P` `R` `E` を使わない (§9)。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "iR4l4j<Space><Esc>");
    assert!(matches!(
        editor.document.objects().next().unwrap().shape,
        Shape::Rect(_)
    ));
}

#[test]
fn ビジュアルモードでもズームと中心化が効く() {
    let mut editor = editor_with_offgrid_line();
    editor.set_view_area(DEFAULT_CANVAS, 1.0);
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v");
    let selected = editor.selection().len();
    feed(&mut editor, "zi");
    assert!((editor.view.zoom() - 1.25).abs() < 1e-9);
    feed(&mut editor, "zz");
    feed(&mut editor, "zo");
    assert_eq!(editor.mode(), Mode::Visual);
    assert_eq!(
        editor.selection().len(),
        selected,
        "ビュー操作は選択を変えない"
    );
}

#[test]
fn ビジュアルモードでもジャンプリストを辿れる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "vG<C-o>");
    assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
    assert_eq!(editor.mode(), Mode::Visual);
}

#[test]
fn 割り当ての無いキーは知らせる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "zq");
    let message = editor.message().expect("知らせが出る");
    assert!(message.is_error);
    assert_eq!(message.text, "no mapping: zq");
}

#[test]
fn 接頭辞の途中では知らせない() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "z");
    assert!(editor.message().is_none());
    assert_eq!(editor.parser.pending_display(), "z");
    // 割り当ての探索中は数字もキーとして引くので、`z3` で確定する
    feed(&mut editor, "3");
    assert_eq!(editor.message().unwrap().text, "no mapping: z3");
}

#[test]
fn モードごとの表で判定する() {
    // `x` はノーマルにはあるが、ドローモードには無い。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "ix");
    assert_eq!(editor.message().unwrap().text, "no mapping: x");
    assert_eq!(editor.mode(), Mode::Draw, "モードは変わらない");
}

#[test]
fn 何も溜まっていないescは知らせない() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "<Esc>");
    assert!(editor.message().is_none());
    feed(&mut editor, "2d<Esc>");
    assert!(editor.message().is_none());
}

#[test]
fn 割り当ての無いキーでマクロの再生は止まる() {
    // エラーで止まる (§4.1)。vim でも未定義のキーは beep して再生を止める。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qalZlq");
    assert_eq!(editor.cursor(), Point::new(112.0, 96.0));
    feed(&mut editor, "@a");
    assert_eq!(editor.cursor(), Point::new(120.0, 96.0), "Z で止まる");
}

#[test]
fn カウント付きの大文字gはグリッドのn行目へ行きxを保つ() {
    let mut editor = editor_at(96.0, 304.0);
    feed(&mut editor, "10G");
    assert_eq!(editor.cursor(), Point::new(96.0, 80.0));
    feed(&mut editor, "3gg");
    assert_eq!(editor.cursor(), Point::new(96.0, 24.0));
}

#[test]
fn 行番号は0始まりでggからのjと同じ所に着く() {
    // `{N}G` ≡ `gg{N}j`。上端にいるときの相対目盛りの N がそのまま行番号になる。
    let mut a = editor_at(96.0, 304.0);
    feed(&mut a, "15G");
    let mut b = editor_at(96.0, 304.0);
    feed(&mut b, "gg15j");
    assert_eq!(a.cursor(), b.cursor());
}

#[test]
fn 行番号はグリッド幅に追従する() {
    let mut editor = editor_at(96.0, 304.0);
    feed(&mut editor, ":set gridwidth=16<CR>");
    feed(&mut editor, "5G");
    assert_eq!(editor.cursor(), Point::new(96.0, 80.0));
}

#[test]
fn キャンバスの外を指したら端で止まる() {
    let mut editor = editor_at(96.0, 304.0);
    feed(&mut editor, "9999G");
    assert_eq!(editor.cursor(), Point::new(96.0, 600.0));
    feed(&mut editor, "9999|");
    assert_eq!(editor.cursor(), Point::new(800.0, 600.0));
}

#[test]
fn カウント無しのggと大文字gは今のまま端へ行く() {
    let mut editor = editor_at(96.0, 304.0);
    feed(&mut editor, "gg");
    assert_eq!(editor.cursor(), Point::new(96.0, 0.0));
    feed(&mut editor, "G");
    assert_eq!(editor.cursor(), Point::new(96.0, 600.0));
}

#[test]
fn 縦棒はグリッドのn列目へ行きyを保つ() {
    let mut editor = editor_at(96.0, 304.0);
    feed(&mut editor, "20|");
    assert_eq!(editor.cursor(), Point::new(160.0, 304.0));
    feed(&mut editor, "|");
    assert_eq!(
        editor.cursor(),
        Point::new(0.0, 304.0),
        "カウント無しは左端"
    );
}

#[test]
fn 格子から外れていても交点に載る() {
    // 位置モーションなので、跳躍で格子から外れていても交点へ戻る (§3.2)。
    let mut editor = editor_at(99.5, 301.25);
    feed(&mut editor, "4G");
    assert_eq!(editor.cursor(), Point::new(96.0, 32.0));
    feed(&mut editor, "4|");
    assert_eq!(editor.cursor(), Point::new(32.0, 32.0));
}

#[test]
fn 絶対位置への移動はジャンプリストに積む() {
    let mut editor = editor_at(96.0, 304.0);
    feed(&mut editor, "10G");
    feed(&mut editor, "20|");
    feed(&mut editor, "<C-o>");
    assert_eq!(editor.cursor(), Point::new(96.0, 80.0));
    feed(&mut editor, "<C-o>");
    assert_eq!(editor.cursor(), Point::new(96.0, 304.0));
}

#[test]
fn ドローモードとビジュアルモードでも効く() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i20|5G<Space><Esc>");
    let object = editor.document.objects().next().unwrap();
    assert_eq!(object.anchor(), Point::new(96.0, 96.0));
    assert_eq!(editor.cursor(), Point::new(160.0, 40.0));

    // ビジュアルでは通った経路が選択に積まれる
    editor.cursor = Point::new(0.0, 64.0);
    feed(&mut editor, "v30|");
    assert_eq!(editor.selection().len(), 1);
}

#[test]
fn オペレータの目的語にも取れる() {
    // 通過ルール (§4.1)。`d5G` は 5 行目までの縦の線分が掠めたものを消す。
    let mut editor = editor_at(96.0, 160.0);
    feed(&mut editor, "i4l<Space><Esc>");
    editor.cursor = Point::new(104.0, 400.0);
    feed(&mut editor, "d5G");
    assert_eq!(editor.document.leaf_count(), 0);
}
