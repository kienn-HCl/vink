//! 書き出しと読み込みのテスト。往復するものが多いので1つにまとめてある。

use super::read::{parse_length, parse_px, read_svg};
use super::write::{escape, number};
use super::*;
use crate::document::{Image, Node, RotatedRect, Shape, Style, Text, hex};
use crate::image::ImageData;
use crate::test_support::TempDir;
use crate::text::BUNDLED_FAMILY;
use kurbo::{Affine, BezPath, Ellipse, Point, Rect, Size, Vec2};
use peniko::Color;
use std::sync::Arc;

#[test]
fn 数値は浮動小数の誤差を落として出す() {
    assert_eq!(number(30.000_000_000_000_004), "30");
    assert_eq!(number(63.999_999_999_999_99), "64");
    assert_eq!(number(400.0), "400");
    assert_eq!(number(12.5), "12.5");
    assert_eq!(number(-0.000_000_1), "0");
    assert_eq!(number(-8.25), "-8.25");
}

#[test]
fn 長さの単位を96dpiでpxに直す() {
    let close = |got: Option<f64>, want: f64| {
        assert!(
            got.is_some_and(|v| (v - want).abs() < 1e-9),
            "{got:?} != {want}"
        );
    };
    close(parse_px("12"), 12.0);
    close(parse_px("12px"), 12.0);
    close(parse_px("1in"), 96.0);
    close(parse_px("2.54cm"), 96.0);
    close(parse_px("25.4mm"), 96.0);
    close(parse_px("72pt"), 96.0);
    close(parse_px("6pc"), 96.0);
    close(parse_px("-5mm"), -5.0 * 96.0 / 25.4);
    for unreadable in ["50%", "2em", "2ex", "1rem"] {
        assert_eq!(parse_px(unreadable), None, "{unreadable}");
    }
    assert_eq!(parse_length("0"), None, "正の値だけ読む");
    assert_eq!(parse_length("-1"), None, "正の値だけ読む");
}

fn document_with_line() -> Document {
    let mut document = Document::default();
    let mut path = BezPath::new();
    path.move_to(Point::new(8.0, 16.0));
    path.line_to(Point::new(24.0, 16.0));
    let object = document.new_object(Shape::Path(path), Style::default());
    for placement in document.append_placements(vec![object.into()]) {
        document.insert_placement(&placement);
    }
    document
}

#[test]
fn 空のドキュメントでも妥当な骨格を出す() {
    let svg = to_svg(&Document::default());
    assert!(svg.starts_with("<?xml"));
    assert!(svg.contains("xmlns=\"http://www.w3.org/2000/svg\""));
    assert!(svg.contains("width=\"800\" height=\"600\""));
    assert!(svg.contains("viewBox=\"0 0 800 600\""));
    assert!(
        svg.contains("<g id=\"layer0\">"),
        "空のレイヤーも残す: {svg}"
    );
    assert!(svg.trim_end().ends_with("</svg>"));
    assert!(!svg.contains("<path"));
}

#[test]
fn 既定のスタイルは線のみで塗りなし() {
    let svg = to_svg(&document_with_line());
    assert!(svg.contains("fill=\"none\""));
    assert!(svg.contains("stroke=\"#000000\""));
    assert!(svg.contains("stroke-width=\"2\""));
    // 描画と同じく、線の端と角は丸 (SVG の既定は平らと尖り)。
    assert!(svg.contains("stroke-linecap=\"round\" stroke-linejoin=\"round\""));
}

#[test]
fn 属性に入ると困る文字を退避する() {
    assert_eq!(escape("a&b<c>\"d\""), "a&amp;b&lt;c&gt;&quot;d&quot;");
}

#[test]
fn 書き出したものを読み直せる() {
    let source = document_with_line();
    let document = from_svg(&to_svg(&source)).expect("読み込めるはず");

    assert_eq!(document.canvas, source.canvas);
    assert_eq!(document.leaf_count(), 1);
    let shape = &document.nth_leaf(0).unwrap().shape;
    assert!(matches!(shape, Shape::Path(_)));
    assert_eq!(shape.to_path().to_svg(), "M8,16 L24,16");
}

#[test]
fn スタイルも読み直せる() {
    let mut source = Document::default();
    let mut path = BezPath::new();
    path.move_to(Point::ZERO);
    path.line_to(Point::new(40.0, 0.0));
    let style = Style {
        stroke: Some(Color::from_rgb8(0x12, 0x34, 0x56)),
        stroke_width: 3.0,
        fill: Some(Color::from_rgb8(0xab, 0xcd, 0xef)),
    };
    let object = source.new_object(Shape::Path(path), style);
    for placement in source.append_placements(vec![object.into()]) {
        source.insert_placement(&placement);
    }

    let document = from_svg(&to_svg(&source)).unwrap();
    assert_eq!(document.nth_leaf(0).unwrap().style, style);
}

#[test]
fn 矩形は矩形のまま読み込まれる() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80">
             <rect x="10" y="20" width="30" height="40" fill="none" stroke="#000000"/>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    assert_eq!(document.canvas, Size::new(100.0, 80.0));
    assert_eq!(document.leaf_count(), 1);
    assert_eq!(
        document.nth_leaf(0).unwrap().shape,
        Shape::rect(Rect::new(10.0, 20.0, 40.0, 60.0))
    );
}

#[test]
fn 円は楕円として読み込まれる() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <circle cx="50" cy="40" r="12" stroke="#000000"/>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let bounds = document.nth_leaf(0).unwrap().bounding_box();
    assert_eq!(bounds, Rect::new(38.0, 28.0, 62.0, 52.0));
}

#[test]
fn 図形と画像と文字の位置も単位を読む() {
    let uri = png_data_uri(4, 3);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300">
                 <rect x="25.4mm" y="1in" width="6pc" height="72pt" stroke="#000000"/>
                 <image x="25.4mm" y="72pt" width="4" height="3" href="{uri}"/>
                 <text x="1in" y="72pt">a</text>
               </svg>"##
    );
    let document = from_svg(&svg).unwrap();
    assert_eq!(
        document.nth_leaf(0).unwrap().shape.bounding_box(),
        Rect::new(96.0, 96.0, 192.0, 192.0)
    );
    assert_eq!(
        document.nth_leaf(1).unwrap().shape.bounding_box(),
        Rect::new(96.0, 96.0, 100.0, 99.0)
    );
    let Shape::Text(text) = &document.nth_leaf(2).unwrap().shape else {
        panic!("文字のはず");
    };
    assert_eq!(text.affine, Affine::translate((96.0, 96.0)));
}

#[test]
fn 矩形と楕円は往復しても種別が保たれる() {
    let mut source = Document::default();
    let style = Style::default();
    let rect = source.new_object(Shape::rect(Rect::new(8.0, 16.0, 40.0, 32.0)), style);
    let ellipse = source.new_object(
        Shape::Ellipse(Ellipse::new(
            Point::new(60.0, 60.0),
            Vec2::new(20.0, 10.0),
            0.0,
        )),
        style,
    );
    let mut layer = source.new_layer("layer0");
    layer.push(rect);
    layer.push(ellipse);
    source.replace_layers(vec![layer]);

    let document = from_svg(&to_svg(&source)).expect("読み込めるはず");
    assert_eq!(document.leaf_count(), 2);
    assert_eq!(
        document.nth_leaf(0).unwrap().shape,
        Shape::rect(Rect::new(8.0, 16.0, 40.0, 32.0))
    );
    assert!(matches!(
        document.nth_leaf(1).unwrap().shape,
        Shape::Ellipse(_)
    ));
    assert_eq!(
        document.nth_leaf(1).unwrap().bounding_box(),
        Rect::new(40.0, 50.0, 80.0, 70.0)
    );
}

fn only_text(document: &Document) -> Text {
    match &document.nth_leaf(0).expect("葉がある").shape {
        Shape::Text(text) => text.clone(),
        other => panic!("文字のはず: {other:?}"),
    }
}

#[test]
fn 文字は往復しても中身とフォントと置き方が保たれる() {
    let mut source = Document::default();
    let mut text = Text::at(
        Point::new(40.0, 80.0),
        "a < b & 日本語".to_owned(),
        "DejaVu Serif".to_owned(),
        20.0,
    );
    let plain = source.new_object(Shape::Text(text.clone()), Style::default());
    text.affine = Affine::rotate(0.5).then_translate(Vec2::new(100.0, 50.0));
    let turned = source.new_object(Shape::Text(text.clone()), Style::default());
    let mut layer = source.new_layer("layer0");
    layer.push(plain);
    layer.push(turned);
    source.replace_layers(vec![layer]);

    let svg = to_svg(&source);
    assert!(
        svg.contains("font-family=\"&apos;DejaVu Serif&apos;, &apos;Noto Sans JP&apos;\""),
        "選んだフォントの次に同梱のフォントを並べる: {svg}"
    );
    assert!(svg.contains(" x=\"40\" y=\"80\""), "{svg}");
    let document = from_svg(&svg).expect("読み込めるはず");
    assert_eq!(document.leaf_count(), 2);
    let read = only_text(&document);
    assert_eq!(read.content, "a < b & 日本語");
    assert_eq!(read.family, "DejaVu Serif");
    assert_eq!(read.size, 20.0);
    assert_eq!(read.affine, Affine::translate((40.0, 80.0)));
    let Shape::Text(read) = &document.nth_leaf(1).unwrap().shape else {
        panic!("文字のはず");
    };
    for (a, b) in read.affine.as_coeffs().iter().zip(text.affine.as_coeffs()) {
        assert!(
            (a - b).abs() < 1e-5,
            "数は6桁に丸めて書く: {:?}",
            read.affine
        );
    }
}

#[test]
fn 改行のある文字は行ごとのtspanで往復する() {
    let mut source = Document::default();
    let mut text = Text::at(
        Point::new(40.0, 80.0),
        "一行目\n\n  三行目 ".to_owned(),
        BUNDLED_FAMILY.to_owned(),
        20.0,
    );
    let plain = source.new_object(Shape::Text(text.clone()), Style::default());
    text.affine = Affine::rotate(0.5).then_translate(Vec2::new(100.0, 50.0));
    let turned = source.new_object(Shape::Text(text.clone()), Style::default());
    let mut layer = source.new_layer("layer0");
    layer.push(plain);
    layer.push(turned);
    source.replace_layers(vec![layer]);

    let svg = to_svg(&source);
    let baselines = text.layout().baselines.clone();
    assert_eq!(baselines.len(), 3, "{baselines:?}");
    assert!(
        svg.contains(&format!(
            "<tspan x=\"40\" y=\"{}\"></tspan>",
            number(80.0 + baselines[1])
        )),
        "空の行も行として書く: {svg}"
    );
    assert!(
        svg.contains("<tspan x=\"0\" y=\"0\">一行目</tspan>"),
        "{svg}"
    );

    let document = from_svg(&svg).expect("読み込めるはず");
    let read = only_text(&document);
    assert_eq!(read.content, "一行目\n\n  三行目 ");
    assert_eq!(read.affine, Affine::translate((40.0, 80.0)));
    let Shape::Text(read) = &document.nth_leaf(1).unwrap().shape else {
        panic!("文字のはず");
    };
    assert_eq!(read.content, "一行目\n\n  三行目 ");
}

#[test]
fn ほかのツールの複数行の文字を読む() {
    // Inkscape 風: 行ごとの tspan が y か dy を持ち、あいだに改行と字下げがある。
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <text xml:space="preserve" style="font-size:10px">
               <tspan x="10" y="20">first</tspan>
               <tspan x="10" dy="12">second <tspan>part</tspan></tspan>
             </text>
           </svg>"##;
    let document = from_svg(svg).expect("読み込めるはず");
    let read = only_text(&document);
    assert_eq!(read.content, "first\nsecond part");
    assert_eq!(read.affine, Affine::translate((10.0, 20.0)));
}

#[test]
fn 同梱のフォントだけなら並べない() {
    let mut source = Document::default();
    let text = Text::at(Point::ZERO, "x".to_owned(), BUNDLED_FAMILY.to_owned(), 16.0);
    let object = source.new_object(Shape::Text(text), Style::default());
    let mut layer = source.new_layer("layer0");
    layer.push(object);
    source.replace_layers(vec![layer]);
    assert!(to_svg(&source).contains("font-family=\"&apos;Noto Sans JP&apos;\""));
}

#[test]
fn ほかのツールの文字を読む() {
    // Inkscape 風: スタイルは style 属性に、本文は tspan に、大きさはグループから継承する。
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g style="font-size:12px">
               <text x="10 20 30" y="40" style="font-family:'Source Han Sans', sans-serif;fill:#ff0000">
                 <tspan>Hello</tspan>
                 <tspan>  world</tspan>
               </text>
               <text x="0" y="0" font-family="serif" font-size="30">x</text>
             </g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    assert_eq!(document.leaf_count(), 2);
    let first = only_text(&document);
    assert_eq!(
        first.content, "Hello world",
        "空白は詰め、tspan は1行につなぐ"
    );
    assert_eq!(first.family, "Source Han Sans");
    assert_eq!(first.size, 12.0);
    assert_eq!(
        first.affine,
        Affine::translate((10.0, 40.0)),
        "x は先頭の値"
    );
    assert_eq!(
        document.nth_leaf(0).unwrap().style.fill,
        Some(Color::from_rgb8(0xff, 0, 0))
    );
    let Shape::Text(second) = &document.nth_leaf(1).unwrap().shape else {
        panic!("文字のはず");
    };
    assert_eq!(second.family, BUNDLED_FAMILY, "総称のフォントは同梱で描く");
    assert_eq!(second.size, 30.0);
}

#[test]
fn 回転した矩形も往復する() {
    let mut source = Document::default();
    let object = source.new_object(
        Shape::Rect(RotatedRect::new(
            Rect::new(80.0, 80.0, 160.0, 120.0),
            std::f64::consts::FRAC_PI_6,
        )),
        Style::default(),
    );
    let mut layer = source.new_layer("layer0");
    layer.push(object);
    source.replace_layers(vec![layer]);

    let text = to_svg(&source);
    assert!(text.contains("<rect"), "矩形のまま出るはず: {text}");
    assert!(
        text.contains("transform=\"rotate(30"),
        "回転が出るはず: {text}"
    );

    let document = from_svg(&text).expect("読み込めるはず");
    let Shape::Rect(rect) = document.nth_leaf(0).unwrap().shape else {
        panic!("矩形のまま戻るはず");
    };
    assert!((rect.rotation - std::f64::consts::FRAC_PI_6).abs() < 1e-9);
    assert!((rect.rect.width() - 80.0).abs() < 1e-9);
    assert!((rect.rect.height() - 40.0).abs() < 1e-9);
}

#[test]
fn 回転した楕円も往復する() {
    let mut source = Document::default();
    let object = source.new_object(
        Shape::Ellipse(Ellipse::new(
            Point::new(50.0, 50.0),
            Vec2::new(30.0, 10.0),
            std::f64::consts::FRAC_PI_4,
        )),
        Style::default(),
    );
    let mut layer = source.new_layer("layer0");
    layer.push(object);
    source.replace_layers(vec![layer]);

    let document = from_svg(&to_svg(&source)).expect("読み込めるはず");
    let Shape::Ellipse(ellipse) = document.nth_leaf(0).unwrap().shape else {
        panic!("楕円のまま戻るはず");
    };
    let (radii, rotation) = ellipse.radii_and_rotation();
    assert!((radii.x - 30.0).abs() < 1e-9);
    assert!((radii.y - 10.0).abs() < 1e-9);
    assert!((rotation - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
}

#[test]
fn polygonは閉じたパスになる() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <polygon points="0,0 10,0 10,10" stroke="#000000"/>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    assert_eq!(
        document.nth_leaf(0).unwrap().shape.to_path().to_svg(),
        "M0,0 L10,0 L10,10 Z"
    );
}

/// 葉の代表点をキャンバス座標で z順に。
fn anchors(document: &Document) -> Vec<Point> {
    document.leaves().map(|leaf| leaf.anchor()).collect()
}

fn close(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-6
}

#[test]
fn 入れ子のグループは木として読まれる() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <g id="outer">
               <path d="M0,0 L10,10" stroke="#000000"/>
               <g id="inner"><path d="M20,20 L30,30" stroke="#000000"/></g>
             </g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    assert_eq!(document.layers().count(), 1);
    assert_eq!(document.leaf_count(), 2);
    let layer = document.layers().next().unwrap();
    assert_eq!(layer.name.as_deref(), Some("outer"));
    assert!(matches!(layer.children[0], Node::Object(_)));
    let Node::Group(inner) = &layer.children[1] else {
        panic!("2つめはグループ: {:?}", layer.children[1]);
    };
    assert_eq!(inner.name.as_deref(), Some("inner"));
    assert_eq!(inner.children.len(), 1);
}

#[test]
fn グループの剛体変換はグループが持ち中の図形は図形のまま() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0">
               <g transform="translate(100 50) rotate(90)">
                 <rect x="0" y="0" width="20" height="10" stroke="#000000"/>
               </g>
             </g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let layer = document.layers().next().unwrap();
    let Node::Group(group) = &layer.children[0] else {
        panic!("グループのまま");
    };
    assert!((group.transform.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert_eq!(group.transform.offset, Vec2::new(100.0, 50.0));
    let Node::Object(rect) = &group.children[0] else {
        panic!("葉");
    };
    // 内側の座標は書いたまま。
    assert_eq!(rect.shape, Shape::rect(Rect::new(0.0, 0.0, 20.0, 10.0)));
    // キャンバスでは (0,0) が (100,50) に、横の辺が下向きになる。
    let leaf = document.leaves().next().unwrap();
    assert!(close(leaf.anchor(), Point::new(100.0, 50.0)));
    let b = leaf.bounding_box();
    assert!((b.width() - 10.0).abs() < 1e-9 && (b.height() - 20.0).abs() < 1e-9);
}

#[test]
fn 入れ子のグループと変換が往復する() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300">
             <g id="base">
               <path d="M8,8 L40,8" stroke="#112233"/>
               <g transform="translate(200 100) rotate(30)">
                 <rect x="-16" y="-8" width="32" height="16" stroke="#000000"/>
                 <g transform="rotate(-45)">
                   <ellipse cx="40" cy="0" rx="12" ry="6" stroke="#000000"/>
                   <path d="M0,0 L0,24" stroke="#000000"/>
                 </g>
               </g>
             </g>
             <g id="top" transform="translate(5 0)"><path d="M0,0 L8,8" stroke="#000000"/></g>
           </svg>"##;
    let first = from_svg(svg).unwrap();
    let written = to_svg(&first);
    assert!(
        written.contains("<g transform=\"translate(200 100) rotate(30)\">"),
        "{written}"
    );
    assert!(
        written.contains("<g transform=\"rotate(-45)\">"),
        "{written}"
    );
    assert!(
        written.contains("<g id=\"top\" transform=\"translate(5 0)\">"),
        "{written}"
    );
    let second = from_svg(&written).unwrap();
    // 書き直しても同じ文字列になる (木の形・変換・図形の種類がそのまま戻る)。
    assert_eq!(to_svg(&second), written);
    let (a, b) = (anchors(&first), anchors(&second));
    assert_eq!(a.len(), 5);
    for (p, q) in a.iter().zip(&b) {
        assert!(close(*p, *q), "{p:?} / {q:?}");
    }
    assert!(matches!(second.nth_leaf(1).unwrap().shape, Shape::Rect(_)));
    assert!(matches!(
        second.nth_leaf(2).unwrap().shape,
        Shape::Ellipse(_)
    ));
}

#[test]
fn matrixは剛体の部分と残りに分けて残りを子へ焼き込む() {
    // 2倍に拡大してから 90° 回して (50, 60) へ運ぶ行列。
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0">
               <g transform="matrix(0 2 -2 0 50 60)">
                 <path d="M0,0 L10,0" stroke="#000000" stroke-width="1"/>
                 <rect x="10" y="10" width="10" height="5" stroke="#000000"/>
               </g>
             </g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let layer = document.layers().next().unwrap();
    let Node::Group(group) = &layer.children[0] else {
        panic!("グループのまま");
    };
    // 剛体の部分 (90° と平行移動) はグループが持つ。
    assert!((group.transform.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert_eq!(group.transform.offset, Vec2::new(50.0, 60.0));
    // 拡大は子の座標へ焼き込み、線幅も同じ割合で太らせる (見た目を保つ)。
    let Node::Object(path) = &group.children[0] else {
        panic!()
    };
    assert!((path.bounding_box().width() - 20.0).abs() < 1e-9);
    assert!((path.style.stroke_width - 2.0).abs() < 1e-9);
    let Node::Object(rect) = &group.children[1] else {
        panic!()
    };
    assert!(
        matches!(rect.shape, Shape::Rect(_)),
        "均等な拡大では矩形のまま"
    );
    // キャンバスでの位置は SVG の意味どおり: (10, 0) → (50, 80)。
    let leaf = document.leaves().next().unwrap();
    assert!(close(leaf.object.anchor(), Point::ZERO));
    assert!(close(
        leaf.world() * Point::new(20.0, 0.0),
        Point::new(50.0, 80.0)
    ));
}

#[test]
fn せん断のある変換を受けた矩形はパスになる() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0"><g transform="skewX(30)">
               <rect x="0" y="0" width="10" height="10" stroke="#000000"/>
             </g></g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    assert!(matches!(
        document.nth_leaf(0).unwrap().shape,
        Shape::Path(_)
    ));
}

#[test]
fn 読めないtransformは属性ごと無視する() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0"><g transform="translate(10 10) wobble(3)">
               <path d="M0,0 L10,0" stroke="#000000"/>
             </g></g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    assert!(close(anchors(&document)[0], Point::ZERO));
}

#[test]
fn 図形のtransformは形へ焼き込む() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <path d="M0,0 L10,0" transform="translate(20 30) scale(3)" stroke="#000000"/>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let object = document.nth_leaf(0).unwrap();
    assert_eq!(object.bounding_box(), Rect::new(20.0, 30.0, 50.0, 30.0));
    // 書いていない線の太さは SVG の初期値 1 で、拡大の3倍が焼き込まれる。
    assert!((object.style.stroke_width - 3.0).abs() < 1e-9);
}

#[test]
fn 線と塗りはグループから継承する() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200" stroke-width="5">
             <g id="layer0" stroke="#ff0000" fill="#00ff00">
               <path d="M0,0 L10,0"/>
               <g stroke="#0000ff">
                 <path d="M0,10 L10,10"/>
                 <path d="M0,20 L10,20" fill="none" stroke-width="1"/>
               </g>
             </g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let styles: Vec<Style> = document.objects().map(|o| o.style).collect();
    let red = Color::from_rgb8(0xff, 0, 0);
    let green = Color::from_rgb8(0, 0xff, 0);
    let blue = Color::from_rgb8(0, 0, 0xff);
    assert_eq!(
        styles,
        vec![
            Style {
                stroke: Some(red),
                stroke_width: 5.0,
                fill: Some(green)
            },
            Style {
                stroke: Some(blue),
                stroke_width: 5.0,
                fill: Some(green)
            },
            Style {
                stroke: Some(blue),
                stroke_width: 1.0,
                fill: None
            },
        ]
    );
}

#[test]
fn 何も読めないグループは作らない() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
             <g id="layer0"><g><use href="#x"/></g><path d="M0,0 L10,0"/></g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let layer = document.layers().next().unwrap();
    assert_eq!(layer.children.len(), 1);
}

#[test]
fn 壊れたsvgはエラーになる() {
    assert!(from_svg("not svg at all").is_err());
}

#[test]
fn 色は6桁のhexになる() {
    assert_eq!(hex(Color::BLACK), "#000000");
    assert_eq!(hex(Color::from_rgb8(0x12, 0xab, 0xff)), "#12abff");
}

fn styles_of(svg: &str) -> Vec<Style> {
    from_svg(svg).unwrap().objects().map(|o| o.style).collect()
}

#[test]
fn 何も書いていない図形はsvgの初期値で読む() {
    // 塗りは黒、線は無し、線の太さは 1。vink のペンの既定を当てると見た目が変わる。
    let styles = styles_of(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <circle cx="50" cy="50" r="20"/>
               </svg>"##,
    );
    assert_eq!(
        styles,
        vec![Style {
            stroke: None,
            stroke_width: 1.0,
            fill: Some(Color::BLACK),
        }]
    );
}

#[test]
fn style属性を読み属性より優先する() {
    let styles = styles_of(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <path d="M0,0 L10,0" stroke="#0000ff" style="fill:none;stroke:#ff0000;stroke-width:6px"/>
               </svg>"##,
    );
    assert_eq!(styles[0].stroke, Some(Color::from_rgb8(255, 0, 0)));
    assert_eq!(styles[0].stroke_width, 6.0);
    assert_eq!(styles[0].fill, None);
}

#[test]
fn gのstyle属性も子へ継承する() {
    let styles = styles_of(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <g style="fill:none;stroke:#00ff00;stroke-width:2">
                   <path d="M0,0 L10,0"/>
                   <path d="M0,10 L10,10" style="stroke:none"/>
                 </g>
               </svg>"##,
    );
    assert_eq!(styles[0].stroke, Some(Color::from_rgb8(0, 255, 0)));
    assert_eq!(styles[0].fill, None);
    assert_eq!(styles[1].stroke, None, "子の style で線を消せる");
}

#[test]
fn いろいろな色の書き方を読む() {
    let styles = styles_of(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <path d="M0,0 L1,0" fill="red"/>
                 <path d="M0,0 L1,0" fill="#0f0"/>
                 <path d="M0,0 L1,0" fill="rgb(0, 0, 255)"/>
                 <path d="M0,0 L1,0" fill="url(#gradient) #123456"/>
                 <path d="M0,0 L1,0" fill="url(#gradient)"/>
               </svg>"##,
    );
    let fills: Vec<Option<Color>> = styles.iter().map(|s| s.fill).collect();
    assert_eq!(
        fills,
        vec![
            Some(Color::from_rgb8(255, 0, 0)),
            Some(Color::from_rgb8(0, 255, 0)),
            Some(Color::from_rgb8(0, 0, 255)),
            Some(Color::from_rgb8(0x12, 0x34, 0x56)),
            // 参照先しか無いもの (グラデーション) は読めないので、継承した初期値の黒。
            Some(Color::BLACK),
        ]
    );
}

#[test]
fn 線の無しも往復する() {
    let mut document = Document::default();
    let mut path = BezPath::new();
    path.move_to(Point::ZERO);
    path.line_to(Point::new(10.0, 10.0));
    let style = Style {
        stroke: None,
        stroke_width: 2.0,
        fill: Some(Color::from_rgb8(1, 2, 3)),
    };
    let object = document.new_object(Shape::Path(path), style);
    let placements = document.append_placements(vec![object.into()]);
    for placement in &placements {
        document.insert_placement(placement);
    }
    let svg = to_svg(&document);
    assert!(svg.contains("stroke=\"none\""), "{svg}");
    assert_eq!(styles_of(&svg), vec![style]);
}

/// 画像1つだけのドキュメント。
fn document_with_image(affine: Affine, width: u16, height: u16) -> Document {
    let mut document = Document::default();
    let data = ImageData::decode(crate::image::tests::png(width, height)).unwrap();
    let shape = Shape::Image(Image {
        affine,
        data: Arc::new(data),
    });
    let object = document.new_object(shape, Style::default());
    for placement in document.append_placements(vec![object.into()]) {
        document.insert_placement(&placement);
    }
    document
}

fn only_image(document: &Document) -> Image {
    match &document.nth_leaf(0).expect("画像が1つある").shape {
        Shape::Image(image) => image.clone(),
        other => panic!("画像のはず: {other:?}"),
    }
}

#[test]
fn 画像は元のバイト列ごと埋め込んで往復する() {
    let source = document_with_image(Affine::translate((40.0, 24.0)), 4, 3);
    let svg = to_svg(&source);
    assert!(
        svg.contains(r#"<image x="40" y="24" width="4" height="3" href="data:image/png;base64,"#),
        "{svg}"
    );
    // 画像はスタイルを持たない (§9)。
    let line = svg.lines().find(|line| line.contains("<image")).unwrap();
    assert!(!line.contains("fill") && !line.contains("stroke"), "{line}");

    let image = only_image(&from_svg(&svg).unwrap());
    assert_eq!(image.affine, Affine::translate((40.0, 24.0)));
    assert_eq!(image.data, only_image(&source).data, "バイト列が変わらない");
}

#[test]
fn 回した画像は行列で往復する() {
    let affine = Affine::translate((100.0, 50.0)) * Affine::rotate(0.5) * Affine::scale(2.0);
    let source = document_with_image(affine, 4, 3);
    let svg = to_svg(&source);
    assert!(svg.contains("transform=\"matrix("), "{svg}");

    let read = only_image(&from_svg(&svg).unwrap()).affine.as_coeffs();
    for (got, want) in read.iter().zip(affine.as_coeffs()) {
        assert!((got - want).abs() < 1e-6, "{read:?} != {affine:?}");
    }
}

#[test]
fn 鏡像の画像も向きを保つ() {
    // 矩形と違い、裏返しや半回転を畳まない。画像は向きで見た目が変わる。
    let affine = Affine::translate((10.0, 10.0)) * Affine::FLIP_X;
    let source = document_with_image(affine, 4, 3);
    let read = only_image(&from_svg(&to_svg(&source)).unwrap()).affine;
    assert_eq!(read, affine);
}

#[test]
fn 下敷きは印付きでsvg直下の先頭に書き下敷きとして読み戻す() {
    let mut source = document_with_image(Affine::translate((40.0, 24.0)), 4, 3);
    let data = ImageData::decode(crate::image::tests::png(8, 6)).unwrap();
    let affine = Affine::translate((0.0, 50.0)) * Affine::scale(100.0);
    source.background = Some(Image {
        affine,
        data: Arc::new(data),
    });
    let svg = to_svg(&source);
    let first = svg.lines().nth(2).expect("<svg> の次の行");
    assert!(
        first.starts_with(r#"  <image data-vink="background" opacity="0.5" transform="matrix("#),
        "図形より下に描かれるよう先頭に置く: {svg}"
    );

    let read = from_svg(&svg).unwrap();
    let background = read.background.clone().expect("下敷きとして読む");
    assert_eq!(background.affine, affine);
    assert_eq!(background.data, source.background.unwrap().data);
    assert_eq!(read.leaf_count(), 1, "下敷きは図形に数えない");
    assert_eq!(only_image(&read).affine, Affine::translate((40.0, 24.0)));
}

#[test]
fn 印の無いsvg直下の画像は図形として読む() {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <image opacity="0.5" width="4" height="3" href="{}"/>
               </svg>"#,
        png_data_uri(4, 3)
    );
    let read = from_svg(&svg).unwrap();
    assert!(read.background.is_none());
    assert_eq!(read.leaf_count(), 1);
}

fn png_data_uri(width: u16, height: u16) -> String {
    ImageData::decode(crate::image::tests::png(width, height))
        .unwrap()
        .to_data_uri()
}

#[test]
fn xlink_hrefの画像も読む() {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
                 <image x="8" y="8" width="8" height="6" xlink:href="{}"/>
               </svg>"#,
        png_data_uri(4, 3)
    );
    let image = only_image(&from_svg(&svg).unwrap());
    assert_eq!(
        image.bounding_box(),
        Rect::new(8.0, 8.0, 16.0, 14.0),
        "画素の 2 倍の大きさで置かれる"
    );
}

#[test]
fn 縦横比が違えば中央に収め_noneなら引き伸ばす() {
    let uri = png_data_uri(4, 2);
    let read = |extra: &str| {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                     <image width="40" height="40" {extra} href="{uri}"/>
                   </svg>"#
        );
        only_image(&from_svg(&svg).unwrap()).bounding_box()
    };
    assert_eq!(
        read(""),
        Rect::new(0.0, 10.0, 40.0, 30.0),
        "既定は収めて中央"
    );
    assert_eq!(
        read(r#"preserveAspectRatio="none""#),
        Rect::new(0.0, 0.0, 40.0, 40.0)
    );
}

#[test]
fn 相対パスの画像はsvgの置き場所から引く() {
    let dir = TempDir::new();
    dir.file("pic.png", crate::image::tests::png(4, 3));
    let svg_path = dir.file(
        "doc.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="pic.png"/></svg>"#,
    );

    let document = read_file(&svg_path).unwrap().document;
    assert_eq!(
        only_image(&document).bounding_box(),
        Rect::new(0.0, 0.0, 4.0, 3.0)
    );
    // 書き出すときは埋め込みになる。
    assert!(to_svg(&document).contains("href=\"data:image/png;base64,"));
}

#[test]
fn ネット上の画像や壊れた画像は読み飛ばす() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg">
                       <image href="https://example.com/a.png" width="4" height="4"/>
                       <image href="data:image/png;base64,AAAA" width="4" height="4"/>
                       <rect width="4" height="4"/>
                     </svg>"#;
    let document = from_svg(svg).unwrap();
    assert_eq!(document.leaf_count(), 1, "矩形だけが残る");
}

#[test]
fn mmの大きさとviewboxの拡縮を図形と線幅に焼き込む() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm"
                          viewBox="0 0 210 297">
             <rect x="10" y="20" width="30" height="40" fill="none" stroke="#000000"
                   stroke-width="1"/>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let scale = 96.0 / 25.4;
    assert!((document.canvas.width - 210.0 * scale).abs() < 1e-9);
    assert!((document.canvas.height - 297.0 * scale).abs() < 1e-9);
    assert!(
        document.layers().next().unwrap().transform.is_identity(),
        "拡縮はレイヤーではなく図形へ焼き込む"
    );
    let leaf = document.leaves().next().unwrap();
    let bounds = leaf.bounding_box();
    for (got, want) in [
        (bounds.x0, 10.0 * scale),
        (bounds.y0, 20.0 * scale),
        (bounds.x1, 40.0 * scale),
        (bounds.y1, 60.0 * scale),
    ] {
        assert!((got - want).abs() < 1e-9, "{bounds:?}");
    }
    assert!((leaf.object.style.stroke_width - scale).abs() < 1e-9);
}

#[test]
fn viewboxの原点のずれと拡縮が図形に効く() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"
                          viewBox="10 20 100 50">
             <rect x="10" y="20" width="10" height="5" fill="none" stroke="#000000"/>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    assert_eq!(document.canvas, Size::new(200.0, 100.0));
    let leaf = document.leaves().next().unwrap();
    assert_eq!(leaf.bounding_box(), Rect::new(0.0, 0.0, 20.0, 10.0));
}

#[test]
fn 恒等のviewboxはレイヤーに余計な変換を付けない() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300"
                          viewBox="0 0 400 300">
             <g id="layer0"><rect x="8" y="16" width="40" height="20" stroke="#000000"/></g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let layer = document.layers().next().unwrap();
    assert!(layer.transform.is_identity(), "{:?}", layer.transform);
    assert!(document.leaves().next().unwrap().is_untransformed());
}

#[test]
fn 縦横比が違えば中央に収め_noneなら引き伸ばす_viewbox() {
    let read = |extra: &str| {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"
                          viewBox="0 0 100 50" {extra}>
                     <rect x="0" y="0" width="10" height="5" fill="none" stroke="#000000"/>
                   </svg>"##
        );
        from_svg(&svg)
            .unwrap()
            .leaves()
            .next()
            .unwrap()
            .bounding_box()
    };
    assert_eq!(read(""), Rect::new(0.0, 50.0, 20.0, 60.0));
    assert_eq!(
        read(r#"preserveAspectRatio="none""#),
        Rect::new(0.0, 0.0, 20.0, 20.0)
    );
}

#[test]
fn 片方だけの大きさや読めない大きさはviewboxから補う() {
    let canvas = |svg: &str| from_svg(svg).unwrap().canvas;
    // width だけなら viewBox の縦横比から高さを補う。
    assert_eq!(
        canvas(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200"
                           viewBox="0 0 100 50"/>"##
        ),
        Size::new(200.0, 100.0)
    );
    // `%` は読めないので、両方読めないのと同じく viewBox の大きさになる。
    assert_eq!(
        canvas(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100%" height="100%"
                           viewBox="0 0 100 50"/>"##
        ),
        Size::new(100.0, 50.0)
    );
    // viewBox だけなら、原点のずれを写してキャンバスは viewBox の大きさ。
    let document = from_svg(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="10 20 100 50">
                 <rect x="10" y="20" width="10" height="5" stroke="#000000"/>
               </svg>"##,
    )
    .unwrap();
    assert_eq!(document.canvas, Size::new(100.0, 50.0));
    assert_eq!(
        document.leaves().next().unwrap().bounding_box(),
        Rect::new(0.0, 0.0, 10.0, 5.0)
    );
    // viewBox も無ければ、読めた方だけ使い、残りは既定のキャンバスの値。
    assert_eq!(
        canvas(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200"/>"#),
        Size::new(200.0, 600.0)
    );
}

#[test]
fn viewboxとレイヤーの変換が重なっても葉と下敷きの位置が正しい() {
    let uri = png_data_uri(4, 2);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"
                      viewBox="0 0 100 50">
                 <image data-vink="background" transform="translate(3 4)" width="4" height="2"
                        href="{uri}"/>
                 <g id="layer0" transform="translate(10 5)">
                   <rect x="0" y="0" width="10" height="5" stroke="#000000" stroke-width="1"/>
                 </g>
               </svg>"##
    );
    let document = from_svg(&svg).unwrap();
    let layer = document.layers().next().unwrap();
    assert!((layer.transform.angle).abs() < 1e-12);
    assert!((layer.transform.offset - Vec2::new(20.0, 10.0)).hypot() < 1e-9);
    let leaf = document.leaves().next().unwrap();
    assert_eq!(leaf.bounding_box(), Rect::new(20.0, 10.0, 40.0, 20.0));
    assert!((leaf.object.style.stroke_width - 2.0).abs() < 1e-9);
    let background = document.background.unwrap();
    assert_eq!(background.bounding_box(), Rect::new(6.0, 8.0, 14.0, 12.0));
}

#[test]
fn レイヤーの外の図形は続くものどうしで重なり順を保つ() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <path d="M0,0 L1,0" stroke="#000000"/>
             <path d="M2,0 L3,0" stroke="#000000"/>
             <g id="layer1"><path d="M4,0 L5,0" stroke="#000000"/></g>
             <path d="M6,0 L7,0" stroke="#000000"/>
             <title>t</title>
             <use href="#x"/>
             <path d="M8,0 L9,0" stroke="#000000"/>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let layers: Vec<_> = document.layers().collect();
    let summary: Vec<_> = layers
        .iter()
        .map(|layer| (layer.name.as_deref(), layer.children.len()))
        .collect();
    assert_eq!(
        summary,
        vec![
            (Some("layer0"), 2),
            (Some("layer1"), 1),
            (Some("layer2"), 2)
        ],
        "`<g>` のあとは別のレイヤー、読めない要素は続きを区切らない"
    );
    let xs: Vec<f64> = document.leaves().map(|leaf| leaf.anchor().x).collect();
    assert_eq!(xs, vec![0.0, 2.0, 4.0, 6.0, 8.0]);
}

#[test]
fn idの無いグループにも直下のgのidと重ならない名前を付ける() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <path d="M0,0 L1,0" stroke="#000000"/>
             <g><path d="M2,0 L3,0" stroke="#000000"/></g>
             <path d="M4,0 L5,0" stroke="#000000"/>
             <g id="layer2"><path d="M6,0 L7,0" stroke="#000000"/></g>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let names: Vec<_> = document
        .layers()
        .map(|layer| layer.name.as_deref())
        .collect();
    assert_eq!(
        names,
        vec![
            Some("layer0"),
            Some("layer1"),
            Some("layer3"),
            Some("layer2")
        ]
    );
}

#[test]
fn 図形だけのファイルはlayer0の1枚になる() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <path d="M0,0 L1,0" stroke="#000000"/>
             <rect x="2" y="2" width="3" height="3" stroke="#000000"/>
           </svg>"##;
    let document = from_svg(svg).unwrap();
    let layers: Vec<_> = document.layers().collect();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].name.as_deref(), Some("layer0"));
    assert_eq!(layers[0].children.len(), 2);
}

fn skipped_of(svg: &str) -> usize {
    read_svg(svg, None).unwrap().skipped
}

#[test]
fn 数えない要素は飛ばした数に入れない() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"
                          xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"
                          width="100" height="100">
             <title>t</title><desc>d</desc><metadata>m</metadata>
             <sodipodi:namedview/>
             <defs/><style>  </style>
             <g></g><g>   </g>
           </svg>"##;
    assert_eq!(skipped_of(svg), 0);
}

#[test]
fn 中身のあるdefsとstyleは1と数える() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <defs><linearGradient id="g"><stop offset="0"/><stop offset="1"/></linearGradient></defs>
             <style>.a { fill: red; }</style>
           </svg>"##;
    assert_eq!(skipped_of(svg), 2);
}

#[test]
fn 読めない要素は入れ子のgの中でも数える() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
             <use href="#a"/>
             <path/>
             <a href="#b"><rect width="10" height="10"/><rect width="10" height="10"/></a>
             <g><use href="#c"/><defs><linearGradient id="g"/></defs></g>
             <g><path d="M0,0 L1,1"/><use href="#d"/></g>
           </svg>"##;
    let read = read_svg(svg, None).unwrap();
    // use, 壊れた path, 中身ごと1と数える a, 入れ子の g の use と defs, 図形と同じ g の use。
    assert_eq!(read.skipped, 6);
    assert_eq!(read.document.leaf_count(), 1);
}

#[test]
fn viewboxつきのファイルは書き直して読み直しても変わらない() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"
                          viewBox="10 20 100 50">
             <g id="base" transform="translate(5 6) rotate(30)">
               <rect x="0" y="0" width="10" height="5" stroke="#112233" stroke-width="2"/>
               <path d="M1,2 L3,4" stroke="#000000"/>
             </g>
             <path d="M10,20 L20,30" stroke="#445566"/>
           </svg>"##;
    let first = from_svg(svg).unwrap();
    let written = to_svg(&first);
    let second = from_svg(&written).unwrap();
    assert_eq!(second.canvas, first.canvas);

    let first_layers: Vec<_> = first.layers().collect();
    let second_layers: Vec<_> = second.layers().collect();
    assert_eq!(first_layers.len(), second_layers.len());
    for (a, b) in first_layers.iter().zip(&second_layers) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.children.len(), b.children.len());
        assert!((a.transform.angle - b.transform.angle).abs() < 1e-5);
        assert!((a.transform.offset - b.transform.offset).hypot() < 1e-5);
    }
    assert_eq!(first.leaf_count(), second.leaf_count());
    for (a, b) in first.leaves().zip(second.leaves()) {
        assert!(
            close(a.anchor(), b.anchor()),
            "{:?} / {:?}",
            a.anchor(),
            b.anchor()
        );
        let (ba, bb) = (a.bounding_box(), b.bounding_box());
        for (x, y) in [
            (ba.x0, bb.x0),
            (ba.y0, bb.y0),
            (ba.x1, bb.x1),
            (ba.y1, bb.y1),
        ] {
            assert!((x - y).abs() < 1e-5, "{ba:?} / {bb:?}");
        }
    }
    assert!(matches!(second.nth_leaf(0).unwrap().shape, Shape::Rect(_)));
    assert!(matches!(second.nth_leaf(1).unwrap().shape, Shape::Path(_)));
}
