//! パスの `a` (末尾から描き足す) と、図形の `c` (消して描き直す) (§4.2)。

use super::*;

/// - 0: 線 (40,40)-(56,40)。赤
/// - 1: グループ (200,104) へ運んで 90° 回したもの。中に
///   - 線 (0,0)-(32,0) → キャンバスでは (200,104)-(200,136)
///   - 矩形 (8,-48)-(40,-32) → キャンバスでは x 232..248, y 112..144
/// - 2: 閉じたパス (40,200)-(56,200)-(56,216)
/// - 3: 線 (40,400)-(56,400)
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
  <g id="layer0">
    <path d="M40,40 L56,40" stroke="#ff0000" stroke-width="3"/>
    <g transform="translate(200 104) rotate(90)">
      <path d="M0,0 L32,0" stroke="#000000"/>
      <rect x="8" y="-48" width="32" height="16" stroke="#0000ff" fill="#00ff00"/>
    </g>
    <path d="M40,200 L56,200 L56,216 Z" stroke="#000000"/>
    <path d="M40,400 L56,400" stroke="#000000"/>
  </g>
</svg>"##;

fn editor() -> Editor {
    editor_from_svg(SVG, 0.0, 0.0)
}

fn leaf_id(editor: &Editor, index: usize) -> ObjectId {
    editor.document.leaves().nth(index).unwrap().id()
}

fn object(editor: &Editor, id: ObjectId) -> Object {
    editor.document.leaf(id).unwrap().object.clone()
}

fn elements(editor: &Editor, id: ObjectId) -> Vec<PathEl> {
    match &object(editor, id).shape {
        Shape::Path(path) => path.elements().to_vec(),
        other => panic!("パスのはず: {other:?}"),
    }
}

fn error(editor: &Editor) -> Option<&str> {
    editor
        .message()
        .filter(|m| m.is_error)
        .map(|m| m.text.as_str())
}

#[test]
fn aでパスの末尾へ移って描き足すと同じパスに繋がる() {
    let mut editor = editor();
    let id = leaf_id(&editor, 0);
    let style = object(&editor, id).style;
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "a");
    assert_eq!(editor.mode(), Mode::Draw);
    assert_eq!(editor.cursor(), Point::new(56.0, 40.0), "末尾へ移る");
    assert_eq!(editor.extending_target(), Some(id));
    feed(&mut editor, "2j<Space>2l<Space>");
    // 描いている途中は、継ぎ足した姿をパスのスタイルで見せる。
    let pieces = editor.drawing_pieces();
    assert_eq!(pieces.len(), 1);
    assert_eq!(pieces[0].1, style);
    feed(&mut editor, "<Esc>");

    assert_eq!(editor.document.leaves().count(), 5, "新しく作らない");
    assert_eq!(
        elements(&editor, id),
        vec![
            PathEl::MoveTo(Point::new(40.0, 40.0)),
            PathEl::LineTo(Point::new(56.0, 40.0)),
            PathEl::LineTo(Point::new(56.0, 56.0)),
            PathEl::LineTo(Point::new(72.0, 56.0)),
        ]
    );
    assert_eq!(object(&editor, id).style, style, "色はそのまま");
    assert_eq!(leaf_id(&editor, 0), id, "重なり順もそのまま");

    feed(&mut editor, "u");
    assert_eq!(elements(&editor, id).len(), 2, "u 1回で描き足す前に戻る");
}

#[test]
fn aで何も描かずに抜ければ変わらない() {
    let mut editor = editor();
    let before = crate::svg::to_svg(&editor.document);
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "a<Esc>");
    assert_eq!(crate::svg::to_svg(&editor.document), before);
    assert!(!editor.is_modified());
}

#[test]
fn aの途中の矩形は別の図形になる() {
    let mut editor = editor();
    let id = leaf_id(&editor, 0);
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "a2j<Space>R2l2j<Space><Esc>");
    assert_eq!(elements(&editor, id).len(), 3, "パスの区間は繋がる");
    let rects = editor
        .document
        .objects()
        .filter(|o| matches!(o.shape, Shape::Rect(_)))
        .count();
    assert_eq!(rects, 2, "元の矩形と、描いた矩形");
    let made = editor.document.leaves().last().unwrap();
    assert_eq!(made.object.style, editor.default_style, "ペンで描く");
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaves().count(), 5);
    assert_eq!(elements(&editor, id).len(), 2);
}

#[test]
fn aで矩形を先に描けば継ぎ足さない() {
    let mut editor = editor();
    let id = leaf_id(&editor, 0);
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "aR2l2j<Space>P2j<Space><Esc>");
    assert_eq!(elements(&editor, id).len(), 2);
    assert_eq!(
        editor.document.leaves().count(),
        7,
        "矩形と線が新しくできる"
    );
}

#[test]
fn aのあとenterで区切った先は新しいパスになる() {
    let mut editor = editor();
    let id = leaf_id(&editor, 0);
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "a2j<Space><CR>2l<Space><Esc>");
    assert_eq!(elements(&editor, id).len(), 3);
    assert_eq!(editor.document.leaves().count(), 6);
    feed(&mut editor, "u");
    assert_eq!(editor.document.leaves().count(), 5);
    assert_eq!(elements(&editor, id).len(), 2);
}

#[test]
fn aで始点を取り消して打ち直すと継ぎ足さない() {
    let mut editor = editor();
    let id = leaf_id(&editor, 0);
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "a<BS>2j<Space>2l<Space><Esc>");
    assert_eq!(elements(&editor, id).len(), 2);
    assert_eq!(editor.document.leaves().count(), 6);
}

#[test]
fn グループの中のパスにaで描き足すとグループの中で繋がる() {
    let mut editor = editor();
    let id = leaf_id(&editor, 1);
    let group = editor.document.location(id).unwrap().0;
    editor.cursor = Point::new(200.0, 120.0);
    feed(&mut editor, "a");
    assert!(close(editor.cursor(), Point::new(200.0, 136.0)));
    feed(&mut editor, "2l<Space><Esc>");
    let leaf = editor.document.leaf(id).unwrap();
    assert!(close(leaf.end_point(), Point::new(216.0, 136.0)));
    assert_eq!(editor.document.location(id), Some((group, 0)));
    match elements(&editor, id).last() {
        Some(PathEl::LineTo(p)) => assert!(close(*p, Point::new(32.0, -16.0)), "{p:?}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn 閉じたパスや矩形のaはエラー() {
    let mut editor = editor();
    editor.cursor = Point::new(48.0, 200.0);
    feed(&mut editor, "a");
    assert_eq!(error(&editor), Some("the path is closed"));
    assert_eq!(editor.mode(), Mode::Normal);

    editor.cursor = Point::new(232.0, 128.0);
    feed(&mut editor, "a");
    assert!(error(&editor).is_some());
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn ccでパスを消して始点から描き直す() {
    let mut editor = editor();
    let id = leaf_id(&editor, 0);
    let style = object(&editor, id).style;
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "cc");
    assert_eq!(editor.mode(), Mode::Draw);
    assert!(!editor.document.contains(id), "消える");
    assert_eq!(editor.cursor(), Point::new(40.0, 40.0), "始点へ移る");
    assert_eq!(editor.drawing_pen(), style, "消した図形のスタイルで描く");
    feed(&mut editor, "2j<Space><Esc>");

    let new = leaf_id(&editor, 0);
    assert_ne!(new, id);
    assert_eq!(object(&editor, new).style, style, "色を受け継ぐ");
    assert_eq!(
        elements(&editor, new),
        vec![
            PathEl::MoveTo(Point::new(40.0, 40.0)),
            PathEl::LineTo(Point::new(40.0, 56.0)),
        ],
        "重なり順も受け継ぐ (先頭のまま)"
    );

    feed(&mut editor, "u");
    assert!(editor.document.contains(id), "u 1回で元の図形に戻る");
    assert!(!editor.document.contains(new));
    assert_eq!(leaf_id(&editor, 0), id);
}

#[test]
fn cで描かずに抜ければ消えたまま() {
    let mut editor = editor();
    let id = leaf_id(&editor, 0);
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "cc<Esc>");
    assert!(!editor.document.contains(id));
    assert_eq!(editor.document.leaves().count(), 4);
    feed(&mut editor, "u");
    assert!(editor.document.contains(id));
}

#[test]
fn グループの中の矩形をcで描き直すとグループの同じ位置に入る() {
    let mut editor = editor();
    let id = leaf_id(&editor, 2);
    let (group, index) = editor.document.location(id).unwrap();
    let leaf = editor.document.leaf(id).unwrap();
    let (anchor, style) = (leaf.anchor(), leaf.object.style);
    editor.cursor = Point::new(232.0, 128.0);
    feed(&mut editor, "cc");
    assert!(close(editor.cursor(), anchor));
    // 矩形を描き、続けて線も描く。2つできたのでグループの中でグループに束ねる。
    feed(&mut editor, "R2l2j<Space>P2l<Space><Esc>");
    let drawn = editor.document.leaves().nth(2).unwrap();
    assert!(matches!(drawn.object.shape, Shape::Rect(_)));
    assert_eq!(drawn.object.style, style);
    assert!(
        close(drawn.bounding_box().origin(), anchor),
        "描いた位置に出る"
    );
    let inner = editor.document.location(drawn.id()).unwrap().0;
    assert_eq!(editor.document.location(inner), Some((group, index)));

    feed(&mut editor, "u");
    assert_eq!(editor.document.location(id), Some((group, index)));
    assert_eq!(editor.document.leaves().count(), 5);
}

#[test]
fn ただ一つの中身をcで消して描かなければグループも消える() {
    const ONE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0"><g transform="translate(8 8)"><path d="M32,32 L48,32"/></g></g>
    </svg>"##;
    let mut editor = editor_from_svg(ONE, 0.0, 0.0);
    let before = crate::svg::to_svg(&editor.document);
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "cc<Esc>");
    let layer = editor.document.layers().next().unwrap().id;
    assert_eq!(
        editor.document.child_count(layer),
        0,
        "空のグループは残さない"
    );
    assert_ne!(layer, ROOT);
    feed(&mut editor, "u");
    assert_eq!(crate::svg::to_svg(&editor.document), before);

    // 描けば、そのグループの中に入る。
    feed(&mut editor, "cc2j<Space><Esc>");
    let drawn = editor.document.leaves().next().unwrap();
    assert!(close(drawn.anchor(), Point::new(40.0, 40.0)));
    let group = editor.document.location(drawn.id()).unwrap().0;
    assert_ne!(group, layer, "グループの中");
}

#[test]
fn 画像や二つ以上の図形のcはエラー() {
    let dir = TempDir::new();
    let mut editor = editor();
    editor.cursor = Point::new(32.0, 32.0);
    feed(&mut editor, "<C-v>4l24j");
    assert_eq!(editor.selection().len(), 2);
    feed(&mut editor, "c");
    assert!(error(&editor).is_some_and(|text| text.contains("single")));
    assert_eq!(editor.mode(), Mode::Visual, "選択は残る");
    feed(&mut editor, "<Esc>");

    let path = dir.join("change.png");
    std::fs::write(&path, png(32, 24)).unwrap();
    let mut editor = editor_at(400.0, 400.0);
    feed(&mut editor, &format!(":image {}<CR>", path.display()));
    editor.cursor = Point::new(400.0, 408.0);
    feed(&mut editor, "cc");
    assert!(error(&editor).is_some());
    assert_eq!(editor.mode(), Mode::Normal);
    assert_eq!(editor.document.leaves().count(), 1, "消さない");
}

#[test]
fn 描き直しと描き足しはドットで繰り返さない() {
    let mut editor = editor();
    editor.cursor = Point::new(48.0, 40.0);
    feed(&mut editor, "cc2j<Space><Esc>");
    editor.cursor = Point::new(48.0, 400.0);
    let before = crate::svg::to_svg(&editor.document);
    feed(&mut editor, ".");
    assert_eq!(crate::svg::to_svg(&editor.document), before);
    assert_eq!(editor.mode(), Mode::Normal);
}
