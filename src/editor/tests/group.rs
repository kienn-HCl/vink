//! グループ (M11): 木の中の図形の操作、`ag`、`:group` `:ungroup`。

use super::*;

/// 図形の入ったグループを (200, 104) へ運び、90° 回した文書。
///
/// - 0: グループの外の線 (40,40)-(56,40)
/// - 1: 線 (0,0)-(32,0) → キャンバスでは (200,104)-(200,136) の縦線
/// - 2: 矩形 (8,-48)-(40,-32) → キャンバスでは x 232..248, y 112..144
/// - 3: グループの外の線 (40,400)-(56,400)
const TURNED_GROUP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
  <g id="layer0">
    <path d="M40,40 L56,40" stroke="#000000"/>
    <g transform="translate(200 104) rotate(90)">
      <path d="M0,0 L32,0" stroke="#000000"/>
      <rect x="8" y="-48" width="32" height="16" stroke="#000000"/>
    </g>
    <path d="M40,400 L56,400" stroke="#000000"/>
  </g>
</svg>"##;

fn editor_with_turned_group() -> Editor {
    editor_from_svg(TURNED_GROUP, 0.0, 0.0)
}

fn leaf_id(editor: &Editor, n: usize) -> ObjectId {
    editor.document.nth_leaf(n).unwrap().id
}

fn leaf_anchor(editor: &Editor, n: usize) -> Point {
    editor.document.leaves().nth(n).unwrap().anchor()
}

fn first_layer(editor: &Editor) -> &Group {
    editor.document.layers().next().unwrap()
}

fn turned_group_id(editor: &Editor) -> ObjectId {
    match &first_layer(editor).children[1] {
        Node::Group(group) => group.id,
        other => panic!("グループのはず: {other:?}"),
    }
}

#[test]
fn 回したグループの中の線を画面で見た位置で掴む() {
    let mut editor = editor_with_turned_group();
    editor.cursor = Point::new(200.0, 120.0);
    assert_eq!(editor.object_under_cursor(), Some(leaf_id(&editor, 1)));
    // 回す前の位置 (横線) には何もない。
    editor.cursor = Point::new(216.0, 104.0);
    assert_eq!(editor.object_under_cursor(), None);
}

#[test]
fn wは葉だけをグループの中まで前順で辿りキャンバスの代表点へ着く() {
    let mut editor = editor_with_turned_group();
    editor.cursor = Point::new(0.0, 0.0);
    let mut landed = Vec::new();
    for _ in 0..4 {
        feed(&mut editor, "w");
        landed.push(editor.cursor());
    }
    let expected = [
        Point::new(40.0, 40.0),
        Point::new(200.0, 104.0),
        Point::new(248.0, 112.0),
        Point::new(40.0, 400.0),
    ];
    for (got, want) in landed.iter().zip(expected) {
        assert!(close(*got, want), "{landed:?}");
    }
    feed(&mut editor, "bb");
    assert!(close(editor.cursor(), Point::new(200.0, 104.0)));
    // 飛んだ先でそのまま掴める。
    feed(&mut editor, "x");
    assert_eq!(editor.document.leaf_count(), 3);
}

#[test]
fn 通過ルールはグループの中の図形にも画面の位置で効く() {
    let mut editor = editor_with_turned_group();
    // 縦線 (x=200, y 104..136) を横切る。
    editor.cursor = Point::new(184.0, 120.0);
    feed(&mut editor, "v4l");
    assert_eq!(editor.selection(), &[leaf_id(&editor, 1)]);
    feed(&mut editor, "<Esc>");
    // 矩形を囲む (完全包含は画面で見た外接矩形で決まる)。
    editor.cursor = Point::new(224.0, 104.0);
    feed(&mut editor, "<C-v>4l6j");
    assert_eq!(editor.selection(), &[leaf_id(&editor, 2)]);
}

#[test]
fn 消すと親のグループの中から消えundoで同じ場所へ戻る() {
    let mut editor = editor_with_turned_group();
    let (line, group) = (leaf_id(&editor, 1), turned_group_id(&editor));
    editor.cursor = Point::new(200.0, 120.0);
    feed(&mut editor, "x");
    assert_eq!(
        editor.document.location(leaf_id(&editor, 1)),
        Some((group, 0))
    );
    feed(&mut editor, "u");
    assert_eq!(editor.document.location(line), Some((group, 0)));
    assert!(close(leaf_anchor(&editor, 1), Point::new(200.0, 104.0)));
}

#[test]
fn 子がすべて消えるとグループごと消えundoで変換ごと戻る() {
    let mut editor = editor_with_turned_group();
    let group = turned_group_id(&editor);
    let before = crate::svg::to_svg(&editor.document);
    // 縦線と矩形を囲んで消す。
    editor.cursor = Point::new(184.0, 96.0);
    feed(&mut editor, "<C-v>9l7jd");
    assert_eq!(editor.document.leaf_count(), 2);
    assert!(!editor.document.contains(group), "空のグループは残さない");
    assert_eq!(first_layer(&editor).children.len(), 2);
    feed(&mut editor, "u");
    assert_eq!(crate::svg::to_svg(&editor.document), before);
    feed(&mut editor, "<C-r>");
    assert!(!editor.document.contains(group));
}

#[test]
fn グループの中の図形をmで動かすと画面の向きに動く() {
    let mut editor = editor_with_turned_group();
    let group = turned_group_id(&editor);
    editor.cursor = Point::new(200.0, 120.0);
    feed(&mut editor, "m3l");
    // プレビューも画面の向き。
    let shown: Vec<Point> = editor.visible_leaves().map(|leaf| leaf.anchor()).collect();
    assert!(close(shown[1], Point::new(224.0, 104.0)), "{shown:?}");
    feed(&mut editor, "<Esc>");
    assert!(close(leaf_anchor(&editor, 1), Point::new(224.0, 104.0)));
    assert!(close(editor.cursor(), Point::new(224.0, 120.0)));
    // グループの中に留まる。
    assert_eq!(
        editor.document.location(leaf_id(&editor, 1)),
        Some((group, 0))
    );
    feed(&mut editor, "u");
    assert!(close(leaf_anchor(&editor, 1), Point::new(200.0, 104.0)));
}

#[test]
fn グループの中の矩形を回しても矩形のまま中心も動かない() {
    let mut editor = editor_with_turned_group();
    let center = |editor: &Editor| {
        editor
            .document
            .leaf(leaf_id(editor, 2))
            .unwrap()
            .bounding_box()
            .center()
    };
    let before = center(&editor);
    editor.cursor = Point::new(248.0, 112.0);
    feed(&mut editor, "R30l<Esc>");
    let object = editor.document.nth_leaf(2).unwrap();
    let Shape::Rect(rect) = object.shape else {
        panic!("矩形のまま: {:?}", object.shape);
    };
    // 内側の座標での回転は 30°。画面では 90° + 30°。
    assert!(
        (rect.rotation - 30f64.to_radians()).abs() < 1e-9,
        "{rect:?}"
    );
    assert!(close(center(&editor), before));
}

#[test]
fn グループの中の図形を画面の軸に沿って拡大する() {
    let mut editor = editor_with_turned_group();
    editor.cursor = Point::new(248.0, 112.0);
    // 画面で横に2倍。内側では縦の辺 (画面の横) が伸びる。
    feed(&mut editor, "S100l<Esc>");
    let b = editor
        .document
        .leaf(leaf_id(&editor, 2))
        .unwrap()
        .bounding_box();
    assert!(
        (b.width() - 32.0).abs() < 1e-6 && (b.height() - 32.0).abs() < 1e-6,
        "{b:?}"
    );
    assert!(matches!(
        editor.document.nth_leaf(2).unwrap().shape,
        Shape::Rect(_)
    ));
}

#[test]
fn ヤンクしたグループの中の図形は画面で見た姿で今のレイヤーへ貼る() {
    let mut editor = editor_with_turned_group();
    editor.cursor = Point::new(248.0, 112.0);
    feed(&mut editor, "yy");
    editor.cursor = Point::new(400.0, 304.0);
    feed(&mut editor, "P");
    assert_eq!(editor.document.leaf_count(), 5);
    let pasted = editor.document.nth_leaf(4).unwrap();
    // 今のレイヤーの直下に入り、回転を焼き込んだ矩形になる。
    assert_eq!(
        editor
            .document
            .location(pasted.id)
            .map(|(parent, _)| parent),
        Some(first_layer(&editor).id)
    );
    let Shape::Rect(rect) = pasted.shape else {
        panic!("矩形のまま")
    };
    assert!((rect.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert!(close(leaf_anchor(&editor, 4), Point::new(400.0, 304.0)));
    let b = editor.document.leaf(pasted.id).unwrap().bounding_box();
    assert!((b.width() - 16.0).abs() < 1e-9 && (b.height() - 32.0).abs() < 1e-9);
}

#[test]
fn 重なり順はグループの中だけで変える() {
    let mut editor = editor_with_turned_group();
    let (line, rect, group) = (
        leaf_id(&editor, 1),
        leaf_id(&editor, 2),
        turned_group_id(&editor),
    );
    editor.cursor = Point::new(200.0, 120.0);
    feed(&mut editor, ">>");
    assert_eq!(editor.document.location(line), Some((group, 1)));
    assert_eq!(editor.document.location(rect), Some((group, 0)));
    // グループの端で止まり、レイヤーの次の線は追い越さない。
    feed(&mut editor, ">>");
    assert_eq!(
        editor.message().map(|m| m.text.as_str()),
        Some("already at the front")
    );
    feed(&mut editor, "u");
    assert_eq!(editor.document.location(line), Some((group, 0)));
    assert_eq!(
        editor.document.location(group).map(|(p, _)| p),
        Some(first_layer(&editor).id)
    );
    assert_ne!(editor.document.location(group).map(|(p, _)| p), Some(ROOT));
}

#[test]
fn 注目点はキャンバス座標で出る() {
    let mut editor = editor_with_turned_group();
    editor.cursor = Point::new(248.0, 112.0);
    feed(&mut editor, "F");
    let points: Vec<Point> = editor.hints().unwrap().hints.iter().map(|h| h.at).collect();
    assert!(close(points[0], Point::new(248.0, 112.0)), "{points:?}");
    assert!(
        close(points[8], Point::new(240.0, 128.0)),
        "中心: {points:?}"
    );
}

#[test]
fn 変換を持つレイヤーへ描いても描いた位置に残る() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="moved" transform="translate(40 8) rotate(90)"><path d="M0,0 L8,0"/></g>
    </svg>"##;
    let mut editor = editor_from_svg(svg, 0.0, 0.0);
    editor.cursor = Point::new(400.0, 304.0);
    feed(&mut editor, "iR4l2j<Space><Esc>");
    let leaf = editor.document.leaves().nth(1).unwrap();
    // 内側の座標へ移して入れるが、画面では描いたとおり。
    let b = leaf.bounding_box();
    assert!(
        close(Point::new(b.x0, b.y0), Point::new(400.0, 304.0)),
        "{b:?}"
    );
    assert!(
        close(Point::new(b.x1, b.y1), Point::new(432.0, 320.0)),
        "{b:?}"
    );
    assert!(matches!(leaf.object.shape, Shape::Rect(_)));
    assert_ne!(leaf.object.bounding_box(), b, "内側の座標で持つ");
    // ペーストも同じ。
    feed(&mut editor, "yyP");
    let pasted = editor.document.leaves().nth(2).unwrap();
    assert_eq!(pasted.bounding_box().size(), b.size());
}

#[test]
fn 編集したものを書き出して開き直してもグループの中に残る() {
    let mut editor = editor_with_turned_group();
    editor.cursor = Point::new(200.0, 120.0);
    feed(&mut editor, "m2j<Esc>:fill #ff0000<CR>");
    let written = crate::svg::to_svg(&editor.document);
    let reread = crate::svg::from_svg(&written).unwrap();
    assert_eq!(crate::svg::to_svg(&reread), written);
    let anchors: Vec<Point> = reread.leaves().map(|leaf| leaf.anchor()).collect();
    assert!(close(anchors[1], Point::new(200.0, 120.0)), "{anchors:?}");
    assert!(
        written.contains("<g transform=\"translate(200 104) rotate(90)\">"),
        "{written}"
    );
}

/// レイヤーの直下を「葉なら o、グループなら g(子の数)」で並べる。
fn top_level(editor: &Editor) -> String {
    first_layer(editor)
        .children
        .iter()
        .map(|node| match node {
            Node::Object(_) => "o".to_string(),
            Node::Group(group) => format!("g{}", group.children.len()),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn group(editor: &Editor, index: usize) -> &Group {
    match &first_layer(editor).children[index] {
        Node::Group(group) => group,
        other => panic!("グループのはず: {other:?}"),
    }
}

/// 2つの線をまとめたグループと、離れたところの線1本。
///
/// - グループ: (96,96)-(112,96) と (96,112)-(112,112)。カーソルは (96,96) に戻す
/// - 線: (96,304)-(112,304)
fn editor_with_group() -> Editor {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space>2h2j<CR>2l<Space><Esc>");
    editor.cursor = Point::new(96.0, 304.0);
    feed(&mut editor, "i2l<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    editor
}

#[test]
fn 一回の作図で二つ以上できたら一つのグループに束ねる() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "iR2l2j<Space>2l2j<Space><Esc>");
    assert_eq!(top_level(&editor), "g2");
    // 1つだけなら素の図形のまま。
    feed(&mut editor, "i2l<Space><Esc>");
    assert_eq!(top_level(&editor), "g2 o");
    // 区切り (Enter) をまたいでも一回の作図。
    feed(&mut editor, "i2l<Space><CR>2j2l<Space>2j<Space><Esc>");
    assert_eq!(top_level(&editor), "g2 o g2");
}

#[test]
fn iからescまでの作図はundo一回で丸ごと戻る() {
    // vim の挿入と同じく、区切りをまたいだ一回の作図と束ねることが1つの undo 単位。
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space><CR>2j2l<Space><Esc>");
    assert_eq!(top_level(&editor), "g2");
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "", "区切りの前の図形も一緒に消える");
    feed(&mut editor, "<C-r>");
    assert_eq!(top_level(&editor), "g2");
}

#[test]
fn 区切りが三つでもundo一回で戻る() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space><CR>2j<Space><CR>2l<Space><Esc>");
    assert_eq!(top_level(&editor), "g3");
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "");
    feed(&mut editor, "u");
    assert_eq!(
        top_level(&editor),
        "",
        "作図の前には何も無いので、それ以上は戻らない"
    );
}

#[test]
fn 一つしか描かなかった作図もundo一回で戻る() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space>2j<Space><Esc>");
    assert_eq!(top_level(&editor), "o");
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "");
}

#[test]
fn 作図のundoはその前の編集を巻き込まない() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "i2l<Space><Esc>");
    feed(&mut editor, "4ji2l<Space><CR>2j<Space><Esc>");
    assert_eq!(top_level(&editor), "o g2");
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "o", "前の作図は残る");
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "");
}

#[test]
fn 作図を含むマクロの再生もundo一回で戻る() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "qai2l<Space><CR>2j<Space><Esc>4jq");
    assert_eq!(top_level(&editor), "g2");
    feed(&mut editor, "@a");
    assert_eq!(top_level(&editor), "g2 g2");
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "g2", "再生した分だけが戻る");
}

#[test]
fn dagはグループごと消しundoで戻す() {
    let mut editor = editor_with_group();
    feed(&mut editor, "dag");
    assert_eq!(top_level(&editor), "o");
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "g2 o");
}

#[test]
fn グループに入っていない図形のagはエラー() {
    let mut editor = editor_with_group();
    editor.cursor = Point::new(96.0, 304.0);
    feed(&mut editor, "dag");
    assert_eq!(
        editor.message().map(|m| m.text.as_str()),
        Some("not in a group")
    );
    assert_eq!(top_level(&editor), "g2 o");
    // ノーマルの `a` は描き足す・打ち足す動詞で、`ag` はオペレータの後ろでだけ目的語になる。
    feed(&mut editor, "a");
    assert_eq!(editor.mode(), Mode::Draw);
    feed(&mut editor, "<Esc>");
    assert_eq!(top_level(&editor), "g2 o");
}

#[test]
fn yagとpでグループごと新しいidで貼る() {
    let mut editor = editor_with_group();
    let original = group(&editor, 0).id;
    feed(&mut editor, "yag");
    editor.cursor = Point::new(400.0, 96.0);
    feed(&mut editor, "p");
    assert_eq!(top_level(&editor), "g2 o g2");
    let pasted = group(&editor, 2);
    assert_ne!(pasted.id, original);
    let ids: Vec<ObjectId> = editor.document.leaves().map(|leaf| leaf.id()).collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "ID は重ならない");
    // 相対配置を保ってカーソルへ。
    assert!(close(anchors(&editor)[3], Point::new(400.0, 96.0)));
    assert!(close(anchors(&editor)[4], Point::new(400.0, 112.0)));
}

#[test]
fn 重なり順のagはグループを同じ親の中で動かす() {
    let mut editor = editor_with_group();
    feed(&mut editor, ">ag");
    assert_eq!(top_level(&editor), "o g2");
    feed(&mut editor, "<lt>ag");
    assert_eq!(top_level(&editor), "g2 o");
}

/// 外側のグループ = [線 (96,96), 内側のグループ = [線 (96,112), 線 (96,128)]]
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
fn ビジュアルでagを重ねると外側のグループへ広げる() {
    let mut editor = nested();
    let outer = group(&editor, 0).id;
    let Node::Group(inner) = &group(&editor, 0).children[1] else {
        panic!()
    };
    let inner = inner.id;
    feed(&mut editor, "vag");
    assert_eq!(editor.selection(), &[inner]);
    feed(&mut editor, "ag");
    assert_eq!(editor.selection(), &[outer]);
    // いちばん外側まで広げたらエラーで、選択はそのまま。
    feed(&mut editor, "ag");
    assert_eq!(
        editor.message().map(|m| m.text.as_str()),
        Some("no outer group")
    );
    assert_eq!(editor.selection(), &[outer]);
    assert_eq!(editor.mode(), Mode::Visual);
    // カウントで段数。
    feed(&mut editor, "<Esc>v2ag");
    assert_eq!(editor.selection(), &[outer]);
}

#[test]
fn カウント付きのagは外側のグループを指す() {
    let mut editor = nested();
    feed(&mut editor, "d2ag");
    assert_eq!(top_level(&editor), "o");
    feed(&mut editor, "u");
    feed(&mut editor, "dag");
    assert_eq!(top_level(&editor), "g1 o", "内側だけが消える");
}

#[test]
fn ステータスラインに出すグループの段数() {
    let mut editor = nested();
    assert_eq!(editor.group_depth_at_cursor(), 2);
    editor.cursor = Point::new(96.0, 96.0);
    assert_eq!(editor.group_depth_at_cursor(), 1);
    editor.cursor = Point::new(96.0, 304.0);
    assert_eq!(editor.group_depth_at_cursor(), 0);
}

#[test]
fn グループを動かし回すと変換だけが変わり中の図形はそのまま() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "iR4l2j<Space><CR>2j4l<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    let children = format!("{:?}", group(&editor, 0).children);
    feed(&mut editor, "vagm2l<Esc>");
    assert_eq!(group(&editor, 0).transform.offset, Vec2::new(16.0, 0.0));
    assert_eq!(format!("{:?}", group(&editor, 0).children), children);
    assert_eq!(editor.mode(), Mode::Normal);
    // 回しても矩形は矩形のまま。
    editor.cursor = Point::new(112.0, 96.0);
    feed(&mut editor, "vagR90l<Esc>");
    let g = group(&editor, 0);
    assert!((g.transform.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert!(matches!(&g.children[0], Node::Object(o) if matches!(o.shape, Shape::Rect(_))));
    assert_eq!(format!("{:?}", g.children), children);
    feed(&mut editor, "uu");
    assert_eq!(
        group(&editor, 0).transform,
        crate::document::Rigid::IDENTITY
    );
}

#[test]
fn グループの拡大縮小は中の図形へ焼き込む() {
    let mut editor = editor_at(96.0, 96.0);
    feed(&mut editor, "iR4l2j<Space><CR>2j4l<Space><Esc>");
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "vag:scale 200<CR>");
    let g = group(&editor, 0);
    assert_eq!(g.transform.angle, 0.0, "回転は持たない");
    let Node::Object(rect) = &g.children[0] else {
        panic!()
    };
    let world = g.transform.affine();
    let b = rect.shape.transformed(world).bounding_box();
    assert!(
        (b.width() - 64.0).abs() < 1e-9 && (b.height() - 32.0).abs() < 1e-9,
        "{b:?}"
    );
    assert!(matches!(rect.shape, Shape::Rect(_)));
    assert!(
        (rect.style.stroke_width - 2.0).abs() < 1e-9,
        "線幅は変えない"
    );
}

#[test]
fn グループに塗ると中の図形すべてに効く() {
    let mut editor = editor_with_group();
    feed(&mut editor, "vag:fill #ff0000<CR>");
    let fills: Vec<bool> = editor
        .document
        .objects()
        .map(|o| o.style.fill.is_some())
        .collect();
    assert_eq!(fills, vec![true, true, false]);
    feed(&mut editor, "u");
    assert!(editor.document.objects().all(|o| o.style.fill.is_none()));
}

#[test]
fn groupで選択集合を束ねungroupでほどく() {
    // 3本の線を別々に描く。
    let mut editor = editor_at(96.0, 96.0);
    for y in [96.0, 160.0, 224.0] {
        editor.cursor = Point::new(96.0, y);
        feed(&mut editor, "i2l<Space><Esc>");
    }
    let before = anchors(&editor);
    // 上の2本を束ねる。グループは束ねたうち最も上のものの位置に入る。
    editor.cursor = Point::new(96.0, 96.0);
    feed(&mut editor, "v8j:group<CR>");
    assert_eq!(top_level(&editor), "g2 o");
    assert_eq!(editor.mode(), Mode::Normal);
    assert_eq!(anchors(&editor), before, "動かない");
    // ほどく (ノーマルではカーソル直下を囲むグループ)。
    feed(&mut editor, ":ungroup<CR>");
    assert_eq!(top_level(&editor), "o o o");
    assert_eq!(anchors(&editor), before);
    // `.` で繰り返せる。カーソルは `v8j` で2本目の上にいる。
    feed(&mut editor, ":group<CR>");
    assert_eq!(top_level(&editor), "o g1 o");
    editor.cursor = Point::new(96.0, 224.0);
    feed(&mut editor, ".");
    assert_eq!(top_level(&editor), "o g1 g1");
    feed(&mut editor, "uuuu");
    assert_eq!(top_level(&editor), "o o o");
}

#[test]
fn 束ねるとグループの中から抜けて共通の親に入る() {
    let mut editor = nested();
    let outer = group(&editor, 0).id;
    // 内側の (96,128) とグループの外の (96,304) を束ねる → 共通の親はレイヤー。
    editor.cursor = Point::new(96.0, 128.0);
    feed(&mut editor, "vf");
    let label = editor
        .hints()
        .unwrap()
        .hints
        .iter()
        .find(|h| h.at == Point::new(96.0, 304.0))
        .unwrap()
        .label
        .clone();
    feed(&mut editor, &label);
    feed(&mut editor, ":group<CR>");
    assert_eq!(top_level(&editor), "g2 g2");
    assert_eq!(group(&editor, 0).id, outer);
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "g2 o");
    // 内側のグループの子を全部束ねると、内側のグループの中に入れ子になる (空にはしない)。
    editor.cursor = Point::new(96.0, 112.0);
    feed(&mut editor, "v2j:group<CR>");
    let Node::Group(inner) = &group(&editor, 0).children[1] else {
        panic!()
    };
    assert_eq!(inner.children.len(), 1);
    assert!(matches!(&inner.children[0], Node::Group(g) if g.children.len() == 2));
}

#[test]
fn レイヤーをまたいで束ねるとエラー() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="a"><path d="M96,96 L112,96"/></g>
      <g id="b"><path d="M96,112 L112,112"/></g>
    </svg>"##;
    let mut editor = editor_from_svg(svg, 96.0, 96.0);
    feed(&mut editor, "vj:group<CR>");
    assert_eq!(
        editor.message().map(|m| m.text.as_str()),
        Some("cannot group across layers")
    );
    assert_eq!(editor.mode(), Mode::Visual, "失敗したらビジュアルへ戻る");
}

#[test]
fn 回したグループをほどいても図形は動かず矩形のまま() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0"><g transform="translate(200 104) rotate(30)">
        <rect x="0" y="0" width="32" height="16"/>
        <path d="M0,32 L32,32"/>
      </g></g>
    </svg>"##;
    let mut editor = editor_from_svg(svg, 200.0, 104.0);
    let before = anchors(&editor);
    feed(&mut editor, ":ungroup<CR>");
    assert_eq!(top_level(&editor), "o o");
    for (a, b) in anchors(&editor).iter().zip(&before) {
        assert!(close(*a, *b), "{a:?} / {b:?}");
    }
    let Shape::Rect(rect) = editor.document.nth_leaf(0).unwrap().shape else {
        panic!("矩形のまま")
    };
    assert!((rect.rotation - 30f64.to_radians()).abs() < 1e-9);
    feed(&mut editor, "u");
    assert_eq!(top_level(&editor), "g2");
    assert!((group(&editor, 0).transform.angle - 30f64.to_radians()).abs() < 1e-12);
}

#[test]
fn 束ねたものを書き出して開き直すとグループのまま() {
    let mut editor = editor_with_group();
    feed(&mut editor, "vagR45l<Esc>");
    let written = crate::svg::to_svg(&editor.document);
    let reread = crate::svg::from_svg(&written).unwrap();
    assert_eq!(crate::svg::to_svg(&reread), written);
    for (a, b) in reread.leaves().map(|l| l.anchor()).zip(anchors(&editor)) {
        assert!(close(a, b));
    }
}
