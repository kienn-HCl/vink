//! ドローモード (§4.2): 頂点、図形、`B` の曲線。

use super::*;

/// 作図中の確定点。まだドキュメントには入っていない。
fn points_of(editor: &Editor) -> Vec<Point> {
    editor.draw().unwrap().points.clone()
}

/// うっすら出ている候補を線分として読む。パス以外や潰れているときは None。
fn preview_line(editor: &Editor) -> Option<Line> {
    match editor.drawing_preview() {
        Some(Shape::Path(path)) => match path.elements() {
            [PathEl::MoveTo(a), PathEl::LineTo(b)] => Some(Line::new(*a, *b)),
            _ => None,
        },
        _ => None,
    }
}

/// 作図中の確定済みを、パスの要素として読む。図形が混ざると先頭の1つだけを見る。
fn path_of(editor: &Editor) -> Vec<PathEl> {
    match editor.drawing_shapes().first() {
        Some(Shape::Path(path)) => path.elements().to_vec(),
        _ => Vec::new(),
    }
}

#[test]
fn rで矩形を描くと矩形のまま入る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iR3l2j<Space><Esc>");
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().shape,
        Shape::rect(Rect::new(80.0, 80.0, 104.0, 96.0))
    );
}

#[test]
fn eで描く楕円は対角の外接矩形に収まる() {
    // 矩形と同じ区間から出るので、`R` と `E` で操作が割れない (§4.2)。
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iE2l1j<Space><Esc>");
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().shape,
        Shape::Ellipse(Ellipse::new(
            Point::new(88.0, 84.0),
            Vec2::new(8.0, 4.0),
            0.0
        ))
    );
}

#[test]
fn 潰れた図形は作られない() {
    let mut editor = editor_at(80.0, 80.0);
    // 縦に動いていないので高さ 0。確定を受け付けない。
    feed(&mut editor, "iR3l<Space><Esc>");
    assert_eq!(editor.document.leaf_count(), 0);
}

#[test]
fn 図形の候補はescでは確定しない() {
    // ESC が捨てるのは未確定の候補だけ。確定には Space が要る (§4.2)。
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iR3l2j<Esc>");
    assert_eq!(editor.document.leaf_count(), 0);
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn spaceで確定した図形はescで残る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iR3l2j<Space><Esc>");
    assert_eq!(
        editor.document.nth_leaf(0).unwrap().shape,
        Shape::rect(Rect::new(80.0, 80.0, 104.0, 96.0))
    );
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn bsは直前に確定した図形を取り消す() {
    // 種類によらず「直前の Space を無かったことにする」で揃えている (§4.2)。
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iR3l2j<Space>");
    assert_eq!(points_of(&editor).len(), 2, "確定点が増える");
    feed(&mut editor, "<BS>");
    assert_eq!(
        points_of(&editor),
        vec![Point::new(80.0, 80.0)],
        "始点だけに戻る"
    );
    feed(&mut editor, "<Esc>");
    assert_eq!(editor.document.leaf_count(), 0, "図形も消えている");
}

#[test]
fn 種類は明示的に変えるまで続く() {
    // 矩形を続けて描くのに R を押し直さなくてよい (§4.2)。
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iR2l2j<Space>2l2j<Space><Esc>");
    assert_eq!(editor.document.leaf_count(), 2);
    for object in editor.document.objects() {
        assert!(matches!(object.shape, Shape::Rect(_)), "2つとも矩形");
    }
}

#[test]
fn pでパスへ戻せる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iR2l2j<Space>P2l2j<Space><Esc>");
    let kinds: Vec<&str> = editor
        .document
        .objects()
        .map(|o| match o.shape {
            Shape::Path(_) => "path",
            Shape::Rect(_) => "rect",
            Shape::Ellipse(_) => "ellipse",
            Shape::Image(_) => "image",
            Shape::Text(_) => "text",
        })
        .collect();
    assert_eq!(kinds, vec!["rect", "path"]);
}

#[test]
fn 矩形を挟むとパスはそこで途切れる() {
    // 図形の起点は「押した瞬間のカーソル」ではなく「直前に確定した点」(§4.2)。
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i3l<Space>R2l2j<Space><Esc>");
    assert_eq!(editor.document.leaf_count(), 2);
    assert_eq!(
        object_path(&editor, 0),
        vec![
            PathEl::MoveTo(Point::new(80.0, 80.0)),
            PathEl::LineTo(Point::new(104.0, 80.0)),
        ]
    );
    assert_eq!(
        editor.document.nth_leaf(1).unwrap().shape,
        Shape::rect(Rect::new(104.0, 80.0, 120.0, 96.0))
    );
}

#[test]
fn iでドローモードに入り始点が置かれる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i");
    assert_eq!(editor.mode(), Mode::Draw);
    assert_eq!(points_of(&editor), vec![Point::new(80.0, 80.0)]);
    // カーソルが始点に重なっている間は候補も出ない
    assert_eq!(preview_line(&editor), None);
}

#[test]
fn 移動だけでは線を確定しない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i3l2j");
    assert_eq!(points_of(&editor), vec![Point::new(80.0, 80.0)]);
    // 始点からカーソルまで候補が出る
    assert_eq!(
        preview_line(&editor),
        Some(Line::new((80.0, 80.0), (104.0, 96.0)))
    );
}

#[test]
fn spaceで頂点を打つと斜め線が引ける() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i3l3j<Space>");
    assert_eq!(
        path_of(&editor),
        vec![
            PathEl::MoveTo(Point::new(80.0, 80.0)),
            PathEl::LineTo(Point::new(104.0, 104.0)),
        ]
    );
    // 打った直後はラバーバンドが消える
    assert_eq!(preview_line(&editor), None);
}

#[test]
fn 同じ位置に頂点を打っても長さ0の線を作らない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i<Space><Space>");
    assert_eq!(points_of(&editor), vec![Point::new(80.0, 80.0)]);
}

#[test]
fn backspaceで頂点を取り消してもカーソルは動かない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i3l<Space>3j<Space><BS>");
    assert_eq!(
        path_of(&editor),
        vec![
            PathEl::MoveTo(Point::new(80.0, 80.0)),
            PathEl::LineTo(Point::new(104.0, 80.0)),
        ]
    );
    // カーソルは取り消した頂点の位置に残り、ラバーバンドが張り直される
    assert_eq!(editor.cursor(), Point::new(104.0, 104.0));
    assert_eq!(
        preview_line(&editor),
        Some(Line::new((104.0, 80.0), (104.0, 104.0)))
    );
}

#[test]
fn backspaceで始点まで消しても打ち直せる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<BS><BS>");
    assert!(path_of(&editor).is_empty());
    assert_eq!(preview_line(&editor), None);
    // 次の Space が新しい始点になる
    feed(&mut editor, "<Space>l<Space>");
    assert_eq!(
        path_of(&editor),
        vec![
            PathEl::MoveTo(Point::new(88.0, 80.0)),
            PathEl::LineTo(Point::new(96.0, 80.0)),
        ]
    );
}

#[test]
fn escで確定してノーマルへ戻る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i5l<Space><Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
    assert!(editor.draw().is_none());
    assert_eq!(editor.document.leaf_count(), 1);
    assert!(editor.is_modified());
}

#[test]
fn 確定時に未確定のラバーバンド区間は捨てられる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i3l<Space>3l<Esc>");
    assert_eq!(
        object_path(&editor, 0),
        vec![
            PathEl::MoveTo(Point::new(80.0, 80.0)),
            PathEl::LineTo(Point::new(104.0, 80.0)),
        ]
    );
}

#[test]
fn 頂点を打たずに抜けてもオブジェクトを作らない() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i<Esc>");
    assert_eq!(editor.document.leaf_count(), 0);
    assert!(!editor.is_modified());

    // 移動だけして頂点を打たなかった場合も同じ
    feed(&mut editor, "ill<Esc>");
    assert_eq!(editor.document.leaf_count(), 0);
}

#[test]
fn enterで確定して続きから新しいパスを始める() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i3l<Space><CR>3j<Space><Esc>");
    // 繋がったパスごとに別オブジェクトになる
    assert_eq!(editor.document.leaf_count(), 2);
    assert_eq!(
        object_path(&editor, 0),
        vec![
            PathEl::MoveTo(Point::new(80.0, 80.0)),
            PathEl::LineTo(Point::new(104.0, 80.0)),
        ]
    );
    assert_eq!(
        object_path(&editor, 1),
        vec![
            PathEl::MoveTo(Point::new(104.0, 80.0)),
            PathEl::LineTo(Point::new(104.0, 104.0)),
        ]
    );
}

#[test]
fn 線を打つ前のenterは始点を置き直すだけ() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i3l<CR>");
    assert_eq!(editor.mode(), Mode::Draw);
    assert_eq!(editor.document.leaf_count(), 0);
    assert_eq!(points_of(&editor), vec![Point::new(104.0, 80.0)]);
}

#[test]
fn 確定後はノーマルモードのモーションが効く() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "il<Space><Esc>gg");
    assert_eq!(editor.cursor(), Point::new(88.0, 0.0));
    assert_eq!(editor.document.leaf_count(), 1);
}

/// パスが点を通っているか (いずれかの区間までの距離がほぼ 0)。
fn passes_through(path: &BezPath, point: Point) -> bool {
    path.segments()
        .map(|seg: PathSeg| seg.nearest(point, 1e-6).distance_sq)
        .fold(f64::INFINITY, f64::min)
        < 1e-6
}

#[test]
fn bで打った点をすべて通るなめらかな曲線になる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iB4l4k<Space>4l4j<Space>4l4k<Space><Esc>");
    let path = only_path(&editor);
    let elements = path.elements();
    assert_eq!(elements.len(), 4, "{elements:?}");
    assert!(
        elements[1..]
            .iter()
            .all(|el| matches!(el, PathEl::CurveTo(..))),
        "{elements:?}"
    );
    for point in [(80, 80), (112, 48), (144, 80), (176, 48)] {
        let point = Point::new(point.0 as f64, point.1 as f64);
        assert!(passes_through(&path, point), "{point:?} を通らない");
    }
    // 継ぎ目で向きが揃っている (前の区間の第2制御点・継ぎ目・次の第1制御点が一直線)。
    let (PathEl::CurveTo(_, c2, joint), PathEl::CurveTo(c1, _, _)) = (elements[1], elements[2])
    else {
        unreachable!()
    };
    let (u, v) = (joint - c2, c1 - joint);
    assert!((u.x * v.y - u.y * v.x).abs() < 1e-6, "{u:?} {v:?}");
    assert_eq!(editor.mode(), Mode::Normal);
    assert!(crate::svg::to_svg(&editor.document).contains('C'));
}

#[test]
fn 曲線の区間が1つだけなら直線になる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iB4l<Space><Esc>");
    assert_eq!(
        only_path(&editor).elements(),
        &[
            PathEl::MoveTo(Point::new(80.0, 80.0)),
            PathEl::LineTo(Point::new(112.0, 80.0))
        ]
    );
}

#[test]
fn pとbを混ぜると直線と曲線が繋がった1本のパスになる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i4l<Space>B4j<Space>4l<Space>P4k<Space><Esc>");
    let path = only_path(&editor);
    let kinds: Vec<&str> = path
        .elements()
        .iter()
        .map(|el| match el {
            PathEl::MoveTo(_) => "M",
            PathEl::LineTo(_) => "L",
            PathEl::CurveTo(..) => "C",
            _ => "?",
        })
        .collect();
    assert_eq!(kinds, ["M", "L", "C", "C", "L"]);
    assert_eq!(editor.document.objects().count(), 1);
}

#[test]
fn 候補を見せるあいだは直前の曲線もカーソルへ向けて曲がる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iB4l4k<Space>4l4j<Space>4l4k");
    // 確定済みの2区間はカーソルを次の点とみなして曲がり、3つ目の点を打ったときと同じ形になる。
    let shown = match &editor.drawing_pieces()[0].0 {
        Shape::Path(path) => path.clone(),
        other => panic!("{other:?}"),
    };
    assert!(matches!(shown.elements()[2], PathEl::CurveTo(..)));
    // 候補は直前の点から始まる曲線。
    match editor.drawing_preview() {
        Some(Shape::Path(path)) => {
            assert_eq!(path.elements()[0], PathEl::MoveTo(Point::new(144.0, 80.0)));
            assert!(matches!(path.elements()[1], PathEl::CurveTo(..)));
        }
        other => panic!("{other:?}"),
    }
    let Some(Shape::Path(preview)) = editor.drawing_preview() else {
        unreachable!()
    };
    feed(&mut editor, "<Space>");
    let Shape::Path(placed) = &editor.drawing_pieces()[0].0 else {
        unreachable!()
    };
    // 打った直後の形は、候補で見せていた形そのまま。
    assert_eq!(placed.elements()[2], shown.elements()[2]);
    assert_eq!(placed.elements()[3], preview.elements()[1]);
}

#[test]
fn backspaceで曲線の点を取り消すと前の区間の曲がりも戻る() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iB4l4k<Space>4l4j<Space><BS><Esc>");
    assert_eq!(
        only_path(&editor).elements(),
        &[
            PathEl::MoveTo(Point::new(80.0, 80.0)),
            PathEl::LineTo(Point::new(112.0, 48.0))
        ]
    );
}

#[test]
fn aで描き足すときもbで曲線を繋げる() {
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "i4l<Space><Esc>");
    editor.cursor = Point::new(80.0, 80.0);
    feed(&mut editor, "aB4j<Space>4l<Space><Esc>");
    let path = only_path(&editor);
    assert!(matches!(path.elements()[1], PathEl::LineTo(_)));
    assert!(matches!(path.elements()[2], PathEl::CurveTo(..)));
    assert!(matches!(path.elements()[3], PathEl::CurveTo(..)));
    assert!(passes_through(&path, Point::new(112.0, 112.0)));
    feed(&mut editor, "u");
    assert_eq!(only_path(&editor).elements().len(), 2);
}

#[test]
fn 曲線の膨らみを通る移動は曲線を掠める() {
    // 弦 (80,80)-(144,80) から上へ膨らんだ曲線。弦には触れず膨らみだけを横切る。
    let mut editor = editor_at(80.0, 80.0);
    feed(&mut editor, "iB4l4k<Space>4l4j<Space><Esc>");
    let path = only_path(&editor);
    let top = path
        .segments()
        .map(|seg: PathSeg| seg.eval(1.0).y.min(seg.eval(0.5).y))
        .fold(f64::INFINITY, f64::min);
    assert!(top < 60.0);
    let object = editor.document.objects().next().unwrap();
    let crossing = Line::new(Point::new(120.0, 40.0), Point::new(120.0, 72.0));
    assert_eq!(object.distance_to_line(crossing), 0.0);
    let beside = Line::new(Point::new(200.0, 40.0), Point::new(200.0, 72.0));
    assert!(object.distance_to_line(beside) > 8.0);
}
