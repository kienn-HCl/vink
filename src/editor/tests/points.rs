//! パスの点の編集 `B` (§4.7) と、区間の直線と曲線の切り替え `~` (§4.1)。

use super::*;

/// (80,80) (112,48) (144,80) を通る曲線を描き、真ん中の頂点にカーソルを置いて `B` で入る。
fn editing_curve() -> Editor {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iB4l4k<Space>4l4j<Space><Esc>");
    editor.cursor = Point::new(112.0, 48.0);
    feed(&mut editor, "B");
    editor
}

/// `at` に振られたラベルを打って掴む。
fn grab(editor: &mut Editor, at: Point) {
    let hints = editor.hints().expect("ラベルが出ている");
    let label = hints
        .hints
        .iter()
        .find(|hint| (hint.at - at).hypot() < 1e-9)
        .unwrap_or_else(|| panic!("{at:?} にラベルが無い: {:?}", hints.hints))
        .label
        .clone();
    feed(editor, &label);
}

fn curves(path: &BezPath) -> Vec<(Point, Point, Point)> {
    path.elements()
        .iter()
        .filter_map(|el| match el {
            PathEl::CurveTo(a, b, c) => Some((*a, *b, *c)),
            _ => None,
        })
        .collect()
}

#[test]
fn bでパスの頂点と制御点にラベルが出る() {
    let editor = editing_curve();
    assert_eq!(editor.mode(), Mode::Points);
    // 頂点3つと、2区間の制御点4つ。
    assert_eq!(editor.hints().unwrap().hints.len(), 7);
    assert_eq!(
        editor.point_edit_target(),
        Some(editor.document.nth_leaf(0).unwrap().id)
    );
}

#[test]
fn 頂点を動かすと両側の制御点も付いて動きescで1回のundoに戻る() {
    let mut editor = editing_curve();
    let before = only_path(&editor);
    grab(&mut editor, Point::new(112.0, 48.0));
    feed(&mut editor, "2j<Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
    let after = only_path(&editor);
    let (old, new) = (curves(&before), curves(&after));
    let down = Vec2::new(0.0, 16.0);
    // 真ん中の頂点 (1本目の終点) と、その両側の制御点が 16 下がる。
    assert!(close(new[0].2, old[0].2 + down));
    assert!(close(new[0].1, old[0].1 + down));
    assert!(close(new[1].0, old[1].0 + down));
    // ほかは動かない。
    assert!(close(new[0].0, old[0].0));
    assert!(close(new[1].1, old[1].1));
    assert!(close(new[1].2, old[1].2));
    feed(&mut editor, "u");
    assert_eq!(only_path(&editor), before);
}

#[test]
fn 制御点を動かすと同じ頂点の反対側が向きを揃え長さは保つ() {
    let mut editor = editing_curve();
    let before = curves(&only_path(&editor));
    // 真ん中の頂点へ入ってくる制御点を掴んで動かす。
    let joint = before[0].2;
    grab(&mut editor, before[0].1);
    feed(&mut editor, "2j");
    assert_eq!(editor.point_edit_label(), Some("SMOOTH"));
    feed(&mut editor, "<Esc>");
    let after = curves(&only_path(&editor));
    assert!(close(after[0].1, before[0].1 + Vec2::new(0.0, 16.0)));
    let (u, v) = (after[0].1 - joint, after[1].0 - joint);
    assert!((u.cross(v)).abs() < 1e-6, "一直線: {u:?} {v:?}");
    assert!(u.dot(v) < 0.0, "反対向き");
    assert!(((after[1].0 - joint).hypot() - (before[1].0 - joint).hypot()).abs() < 1e-9);
    // ほかの頂点の制御点は動かない。
    assert!(close(after[0].0, before[0].0));
    assert!(close(after[1].1, before[1].1));
}

#[test]
fn cで掴んだ制御点だけを動かす() {
    let mut editor = editing_curve();
    let before = curves(&only_path(&editor));
    grab(&mut editor, before[0].1);
    feed(&mut editor, "c");
    assert_eq!(editor.point_edit_label(), Some("CORNER"));
    feed(&mut editor, "2j<Esc>");
    let after = curves(&only_path(&editor));
    assert!(close(after[0].1, before[0].1 + Vec2::new(0.0, 16.0)));
    assert!(close(after[1].0, before[1].0), "反対側は動かない");
}

#[test]
fn 角になった頂点の制御点はそのまま掴んでも反対側を揃えない() {
    let mut editor = editing_curve();
    let before = curves(&only_path(&editor));
    grab(&mut editor, before[0].1);
    feed(&mut editor, "c2j");
    // 掴み直すと、いまの形 (角) から始まる。
    feed(&mut editor, "f");
    grab(&mut editor, before[1].0);
    assert_eq!(editor.point_edit_label(), Some("CORNER"));
    feed(&mut editor, "2k<Esc>");
    let after = curves(&only_path(&editor));
    assert!(close(after[0].1, before[0].1 + Vec2::new(0.0, 16.0)));
    assert!(close(after[1].0, before[1].0 + Vec2::new(0.0, -16.0)));
}

#[test]
fn 変えずに抜けると履歴に積まない() {
    let mut editor = editing_curve();
    feed(&mut editor, "<Esc><Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
    // 1回の undo で描いたパスごと消える (編集の分が積まれていない)。
    feed(&mut editor, "u");
    assert_eq!(editor.document.objects().count(), 0);
}

#[test]
fn パス以外の上ではbはエラーになる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iR4l4j<Space><Esc>");
    editor.cursor = Point::new(80.0, 80.0);
    feed(&mut editor, "B");
    assert_eq!(editor.mode(), Mode::Normal);
    assert!(editor.hints().is_none());
}

#[test]
fn 回したグループの中のパスも見た目の位置で動かせる() {
    let mut editor = editor_at(96.0, 96.0);
    // 2本描くとグループにまとまる。グループごと 90° 回す。
    feed(&mut editor, "i4l<Space><CR>4j<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "vagR90l<Esc>");
    let id = editor.document.nth_leaf(0).unwrap().id;
    let canvas = |editor: &Editor| {
        let leaf = editor.document.leaf(id).unwrap();
        let Shape::Path(path) = &leaf.object.shape else {
            panic!()
        };
        leaf.world() * path.clone()
    };
    let before = canvas(&editor);
    let PathEl::MoveTo(start) = before.elements()[0] else {
        panic!()
    };
    editor.cursor = start;
    feed(&mut editor, "B");
    grab(&mut editor, start);
    feed(&mut editor, "2l<Esc>");
    let PathEl::MoveTo(moved) = canvas(&editor).elements()[0] else {
        panic!()
    };
    assert!(close(moved, start + Vec2::new(16.0, 0.0)), "{moved:?}");
    assert!(close(
        canvas(&editor).elements()[1].end_point().unwrap(),
        before.elements()[1].end_point().unwrap()
    ));
}

fn kinds(path: &BezPath) -> String {
    path.elements()
        .iter()
        .map(|el| match el {
            PathEl::MoveTo(_) => 'M',
            PathEl::LineTo(_) => 'L',
            PathEl::QuadTo(..) => 'Q',
            PathEl::CurveTo(..) => 'C',
            PathEl::ClosePath => 'Z',
        })
        .collect()
}

fn collinear_opposite(u: Vec2, v: Vec2) -> bool {
    u.cross(v).abs() < 1e-6 * u.hypot() * v.hypot() && u.dot(v) < 0.0
}

#[test]
fn 直線の区間を曲げてもう一度押すと直線に戻る() {
    let mut editor = editor_at(80.0, 80.0);
    // (80,80) → (112,80) → (112,112) → (144,112)
    feed(&mut editor, "i4l<Space>4j<Space>4l<Space><Esc>");
    let before = only_path(&editor);
    editor.cursor = Point::new(112.0, 96.0);
    feed(&mut editor, "~");
    let bent = only_path(&editor);
    assert_eq!(kinds(&bent), "MLCL");
    // 端点は変わらない。
    assert_eq!(
        bent.elements()[2].end_point(),
        before.elements()[2].end_point()
    );
    assert_eq!(bent.elements()[1], before.elements()[1]);
    assert_eq!(bent.elements()[3], before.elements()[3]);
    feed(&mut editor, "~");
    assert_eq!(only_path(&editor), before);
    feed(&mut editor, "uu");
    assert_eq!(only_path(&editor), before);
    feed(&mut editor, "<C-r>");
    assert_eq!(only_path(&editor), bent);
}

#[test]
fn 前後の無い直線は進む向きの左へ膨らむ() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i12l<Space><Esc>");
    editor.cursor = Point::new(128.0, 80.0);
    feed(&mut editor, "~");
    let path = only_path(&editor);
    let PathEl::CurveTo(c1, c2, end) = path.elements()[1] else {
        panic!("{path:?}")
    };
    assert_eq!(end, Point::new(176.0, 80.0));
    // 右へ進む線は上 (y が小さいほう) へ、弦の 1/4 だけ膨らむ。
    let middle = kurbo::CubicBez::new(Point::new(80.0, 80.0), c1, c2, end).eval(0.5);
    assert!((middle.y - (80.0 - 24.0)).abs() < 1e-9, "{middle:?}");
}

#[test]
fn 曲線の区間は端点を結ぶ直線になる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iB4l4k<Space>4l4j<Space>4l4k<Space><Esc>");
    editor.cursor = Point::new(144.0, 80.0);
    feed(&mut editor, "~");
    let path = only_path(&editor);
    assert_eq!(kinds(&path), "MCLC");
    assert_eq!(path.elements()[2], PathEl::LineTo(Point::new(144.0, 80.0)));
}

#[test]
fn 曲線の隣の直線を曲げると継ぎ目がなめらかになる() {
    // (描くキー、直線の上の点、継ぎ目の前の要素の番号)。直線が曲線の後ろにあるときと、前にあるとき。
    for (keys, on_line, before) in [
        ("iB4l4k<Space>4l4j<Space>P4l<Space><Esc>", 160.0, 2),
        ("i4l<Space>B4l4k<Space>4l4j<Space><Esc>", 96.0, 1),
    ] {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, keys);
        editor.cursor = Point::new(on_line, 80.0);
        feed(&mut editor, "~");
        let path = only_path(&editor);
        assert_eq!(kinds(&path), "MCCC", "{keys}");
        let (PathEl::CurveTo(_, c2, joint), PathEl::CurveTo(c1, _, _)) =
            (path.elements()[before], path.elements()[before + 1])
        else {
            unreachable!()
        };
        assert!(
            collinear_opposite(c2 - joint, c1 - joint),
            "{keys}: {c2:?} {joint:?} {c1:?}"
        );
    }
}

#[test]
fn ドットで別の区間にも繰り返せる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i4l<Space>4j<Space>4l<Space><Esc>");
    editor.cursor = Point::new(96.0, 80.0);
    feed(&mut editor, "~");
    editor.cursor = Point::new(128.0, 112.0);
    feed(&mut editor, ".");
    assert_eq!(kinds(&only_path(&editor)), "MCLC");
}

#[test]
fn パス以外の上ではエラーになり何も変えない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iR4l4j<Space><Esc>");
    let before = format!("{:?}", editor.document.objects().collect::<Vec<_>>());
    editor.cursor = Point::new(80.0, 80.0);
    feed(&mut editor, "~");
    assert_eq!(
        format!("{:?}", editor.document.objects().collect::<Vec<_>>()),
        before
    );
}

#[test]
fn 閉じる線も曲げられる() {
    let mut path = BezPath::new();
    path.move_to((80.0, 80.0));
    path.line_to((144.0, 80.0));
    path.line_to((144.0, 144.0));
    path.close_path();
    let mut editor = editor_with_shapes(vec![Shape::Path(path)]);
    // 閉じる線 (144,144) → (80,80) の上。
    editor.cursor = Point::new(112.0, 112.0);
    feed(&mut editor, "~");
    let bent = only_path(&editor);
    assert_eq!(kinds(&bent), "MLLCZ");
    assert_eq!(bent.elements()[3].end_point(), Some(Point::new(80.0, 80.0)));
    // 戻すと閉じる線は明示した直線になる (形は同じ)。
    feed(&mut editor, "~");
    assert_eq!(kinds(&only_path(&editor)), "MLLLZ");
}
