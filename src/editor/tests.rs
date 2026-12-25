//! エディタのテスト。打鍵を流して振る舞いを確かめる。

use super::ex::parse_color;
use super::*;
use crate::document::Object;
use peniko::Color;

#[cfg(test)]
mod basics {
    use super::*;
    use crate::document::{DEFAULT_CANVAS, RotatedRect};
    use crate::input::key::Key;
    use kurbo::PathEl;
    use kurbo::Size;

    pub(super) fn editor_at(x: f64, y: f64) -> Editor {
        Editor {
            cursor: Point::new(x, y),
            ..Editor::default()
        }
    }

    /// vim風記法の文字列を順に食わせる。
    pub(super) fn feed(editor: &mut Editor, keys: &str) {
        for key in Key::parse_seq(keys).unwrap() {
            editor.feed_key(key);
        }
    }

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

    /// (x, y) から右へ 2グリッドの線を1本描く。描き終わるとカーソルは終点に残る。
    ///
    /// 始点はグリッドの倍数に置く。代表点 (= 始点) も自動的に交点に乗る。
    fn draw_line_at(editor: &mut Editor, x: f64, y: f64) {
        assert_eq!(x % DEFAULT_GRID, 0.0, "始点はグリッド交点に置く");
        assert_eq!(y % DEFAULT_GRID, 0.0, "始点はグリッド交点に置く");
        editor.cursor = Point::new(x, y);
        feed(editor, "i2l<Space><Esc>");
    }

    /// `draw_line_at(x, y)` で描いた線の代表点。代表点はパスの始点 (§4.1)。
    fn anchor_of(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    /// カーソル直下のオブジェクトが z順で何番目か。
    pub(super) fn z_under_cursor(editor: &Editor) -> Option<usize> {
        let id = editor.object_under_cursor()?;
        editor.document.leaves().position(|leaf| leaf.id() == id)
    }

    /// ドキュメントにあるオブジェクトの代表点を z順に並べる。
    fn anchors(editor: &Editor) -> Vec<Point> {
        editor.document.objects().map(|o| o.anchor()).collect()
    }

    // --- M1 から引き継いだカーソル移動 ---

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

    // --- ドローモード (§4.2、頂点方式) ---

    /// 確定済みオブジェクトのパス要素を取り出す。
    fn object_path(editor: &Editor, index: usize) -> Vec<PathEl> {
        editor
            .document
            .nth_leaf(index)
            .unwrap()
            .shape
            .to_path()
            .elements()
            .to_vec()
    }

    #[test]
    fn グリッドを広げてもwの着地点で掴める() {
        // 許容半径を既定値で固定していた頃は、`:set gridwidth=32` のあと `w` で飛んだ先が
        // 対象から 16px 離れ、`x` が黙って空振りしていた。
        for width in [8.0_f64, 16.0, 32.0, 64.0] {
            let mut editor =
                editor_with_shapes(vec![Shape::rect(Rect::new(80.0, 80.0, 160.0, 160.0))]);
            editor.cursor = Point::new(8.0, 8.0);
            feed(&mut editor, &format!(":set gridwidth={width}<CR>w"));
            feed(&mut editor, "x");
            assert_eq!(
                editor.document.leaf_count(),
                0,
                "grid={width} で w の着地点から x が効かない"
            );
        }
    }

    // --- 図形挿入 (§4.2 の `R` `C`) ---

    /// レイヤーを差し替えて図形を並べる。z順は引数の順。
    pub(super) fn editor_with_shapes(shapes: Vec<Shape>) -> Editor {
        let mut editor = Editor::default();
        let mut layer = editor.document.new_layer("layer0");
        for shape in shapes {
            let object = editor.document.new_object(shape, Style::default());
            layer.push(object);
        }
        editor.document.replace_layers(vec![layer]);
        editor
    }

    #[test]
    fn wで飛んだ図形の上でそのまま編集できる() {
        // 代表点が輪郭から離れていると、着地した先で `x` が空振りする。
        // 楕円の中心を代表点にしていた頃に実際に起きた (§9)。
        let shapes = vec![
            Shape::rect(Rect::new(400.0, 304.0, 464.0, 344.0)),
            Shape::Ellipse(Ellipse::new(
                Point::new(544.0, 344.0),
                Vec2::new(48.0, 32.0),
                0.0,
            )),
        ];
        for index in 0..shapes.len() {
            let mut editor = editor_with_shapes(shapes.clone());
            editor.cursor = Point::new(8.0, 8.0);
            feed(&mut editor, &"w".repeat(index + 1));
            feed(&mut editor, "x");
            assert_eq!(
                editor.document.leaf_count(),
                shapes.len() - 1,
                "{}番目の図形へ w で飛んだ先で x が効かない",
                index
            );
        }
    }

    #[test]
    fn 図形の代表点は輪郭の上にある() {
        for shape in [
            Shape::rect(Rect::new(400.0, 304.0, 464.0, 344.0)),
            Shape::Ellipse(Ellipse::new(
                Point::new(544.0, 344.0),
                Vec2::new(48.0, 32.0),
                0.0,
            )),
        ] {
            let editor = editor_with_shapes(vec![shape]);
            let object = editor.document.nth_leaf(0).unwrap();
            assert!(
                object.distance_to(object.anchor()) <= editor.hit_radius(),
                "代表点 {:?} が輪郭から離れている",
                object.anchor()
            );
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

    // --- オブジェクトを対象に取る操作 (§3.2, §4.1) ---

    #[test]
    fn カーソル直下のオブジェクトを判定する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        assert_eq!(z_under_cursor(&editor), Some(0));

        // 線から許容半径を超えて離れると外れる
        let radius = editor.hit_radius();
        editor.cursor = Point::new(96.0, 96.0 + radius * 2.0);
        assert_eq!(z_under_cursor(&editor), None);
        // 半径ぎりぎりなら拾う
        editor.cursor = Point::new(96.0, 96.0 + radius);
        assert_eq!(z_under_cursor(&editor), Some(0));
    }

    #[test]
    fn グリッドを細かくしても画面の4pxぶんは掴める() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        feed(&mut editor, ":set gridwidth=1<CR>");
        editor.cursor = Point::new(100.0, 100.0);
        assert_eq!(z_under_cursor(&editor), Some(0));
        editor.cursor = Point::new(100.0, 101.0);
        assert_eq!(z_under_cursor(&editor), None);

        // 拡大すれば同じ 4px が短い長さになり、細かく狙える。格子1つぶんよりは縮まない。
        editor.cursor = Point::new(100.0, 100.0);
        feed(&mut editor, "3zi");
        assert_eq!(z_under_cursor(&editor), None);
        feed(&mut editor, "20zi");
        assert_eq!(editor.hit_radius(), 1.0);
    }

    #[test]
    fn 重なった線はz順で上のものを拾う() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        assert_eq!(z_under_cursor(&editor), Some(1));
    }

    #[test]
    fn wで次のオブジェクトの代表点へ飛ぶ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        assert_eq!(
            anchors(&editor),
            vec![anchor_of(96.0, 96.0), anchor_of(296.0, 200.0)]
        );

        // どのオブジェクトにも乗っていない位置からは先頭へ
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), anchor_of(96.0, 96.0));
        // 乗っている状態からは次へ
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), anchor_of(296.0, 200.0));
        // 末尾では止まる
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), anchor_of(296.0, 200.0));
    }

    #[test]
    fn bで前のオブジェクトへ戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);

        // 描き終わったカーソルは2本目の線の上にある
        feed(&mut editor, "b");
        assert_eq!(
            editor.cursor(),
            anchor_of(96.0, 96.0),
            "乗っている線の1つ前へ"
        );
        feed(&mut editor, "b");
        assert_eq!(editor.cursor(), anchor_of(96.0, 96.0), "先頭で止まる");

        // どこにも乗っていない位置からは末尾へ
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "b");
        assert_eq!(editor.cursor(), anchor_of(296.0, 200.0));
    }

    #[test]
    fn wはカウントで飛ばせる() {
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0 + f64::from(i) * 200.0, 96.0);
        }
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "3w");
        assert_eq!(editor.cursor(), anchor_of(496.0, 96.0));
    }

    #[test]
    fn オブジェクトが無ければwは動かない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), Point::new(80.0, 80.0));
    }

    /// `draw_line_at(x, y)` で描いた線の末尾。右へ 2グリッドの終点。
    fn end_of(x: f64, y: f64) -> Point {
        Point::new(x + 2.0 * DEFAULT_GRID, y)
    }

    #[test]
    fn eで乗っているオブジェクトの末尾へ飛ぶ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);

        // 始点に乗っていれば、そのオブジェクトの末尾へ
        editor.cursor = anchor_of(96.0, 96.0);
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), end_of(96.0, 96.0));
        // 末尾にいれば、次のオブジェクトの末尾へ
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), end_of(296.0, 200.0));
        // 最後のオブジェクトの末尾では止まる
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), end_of(296.0, 200.0));
    }

    #[test]
    fn どこにも乗っていなければeは先頭のオブジェクトの末尾へ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), end_of(96.0, 96.0));
    }

    #[test]
    fn eはカウントで飛ばせる() {
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0 + f64::from(i) * 200.0, 96.0);
        }
        // 始点から 2e: 1回目で自分の末尾、2回目で次の末尾 (vim の 2e と同じ)
        editor.cursor = anchor_of(96.0, 96.0);
        feed(&mut editor, "2e");
        assert_eq!(editor.cursor(), end_of(296.0, 96.0));
        // 乗っていない位置からの 3e は3つ目の末尾
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "3e");
        assert_eq!(editor.cursor(), end_of(496.0, 96.0));
    }

    #[test]
    fn 繋いで描いた線はeで順に辿れる() {
        // 前の線の末尾は次の線の始点でもある。そこでは次の線に乗っているとみなす (§9)。
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "i2l<Space><CR>2j<Space><Esc>");
        assert_eq!(editor.document.leaf_count(), 2);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), Point::new(112.0, 96.0));
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), Point::new(112.0, 112.0));
    }

    #[test]
    fn オブジェクトが無ければeは動かない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), Point::new(80.0, 80.0));
    }

    #[test]
    fn wとeで矩形と楕円の両端を行き来する() {
        let mut editor = editor_with_shapes(vec![
            Shape::rect(Rect::new(80.0, 80.0, 160.0, 120.0)),
            Shape::Ellipse(Ellipse::new(
                Point::new(400.0, 304.0),
                Vec2::new(48.0, 32.0),
                0.0,
            )),
        ]);
        editor.cursor = Point::new(8.0, 400.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), Point::new(80.0, 80.0), "矩形の代表点");
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), Point::new(160.0, 120.0), "対角の角");
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), Point::new(448.0, 304.0), "楕円の右端");
        feed(&mut editor, "e");
        assert_eq!(editor.cursor(), Point::new(352.0, 304.0), "楕円の左端");
        // 末尾の上でもその図形を掴める
        feed(&mut editor, "x");
        assert_eq!(editor.document.leaf_count(), 1);
    }

    #[test]
    fn deは末尾までの線分が掠めたものを消す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        editor.cursor = anchor_of(96.0, 96.0);
        feed(&mut editor, "de");
        assert_eq!(anchors(&editor), vec![anchor_of(296.0, 200.0)]);
    }

    #[test]
    fn eはジャンプリストに積む() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "e<C-o>");
        assert_eq!(editor.cursor(), Point::new(0.0, 400.0));
    }

    #[test]
    fn 作図中のeで既存の線の末尾へ繋ぐ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 200.0);
        feed(&mut editor, "ie<Space><Esc>");
        assert_eq!(editor.document.leaf_count(), 2);
        let last = editor.document.nth_leaf(1).unwrap();
        assert_eq!(last.end_point(), end_of(96.0, 96.0));
    }

    #[test]
    fn dwで次のオブジェクトを削除する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        editor.cursor = Point::new(0.0, 400.0);

        feed(&mut editor, "dw");
        assert_eq!(editor.document.leaf_count(), 1);
        assert_eq!(anchors(&editor), vec![anchor_of(296.0, 200.0)]);
    }

    #[test]
    fn カウント付きのdwで複数まとめて削除する() {
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0 + f64::from(i) * 200.0, 96.0);
        }
        editor.cursor = Point::new(0.0, 400.0);

        feed(&mut editor, "2dw");
        assert_eq!(editor.document.leaf_count(), 1);
        assert_eq!(anchors(&editor), vec![anchor_of(496.0, 96.0)]);
    }

    #[test]
    fn xでカーソル直下のオブジェクトを削除する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);

        // 2本目の終点にカーソルが残っている
        feed(&mut editor, "x");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)]);

        // 何も無いところで押しても何も起きない
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "x");
        assert_eq!(editor.document.leaf_count(), 1);
    }

    #[test]
    fn 位置モーションは通過ルールで対象を決める() {
        // 掠める線分の上にあるものだけが対象 (§4.1)。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        draw_line_at(&mut editor, 96.0, 304.0); // ずっと下

        // 上の線の始点から真下へ抜ける。下の線には届かない距離で止める。
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "d5j");
        assert_eq!(
            anchors(&editor),
            vec![anchor_of(96.0, 304.0)],
            "通った線分が掠めたものだけ消える"
        );
    }

    #[test]
    fn 通過ルールは掠めなければ対象にしない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        // 線から許容半径を超えて離れた場所を横切る
        let radius = editor.hit_radius();
        editor.cursor = Point::new(96.0, 96.0 + radius * 4.0);
        feed(&mut editor, "d5l");
        assert_eq!(editor.document.leaf_count(), 1, "掠めていないので消えない");
    }

    #[test]
    fn dwは経路上のオブジェクトをまとめて対象にする() {
        // 一直線に3本並べると、w のジャンプ線分が間のものも掠める。
        // vim の `dw` が単語間の空白ごと消すのと同じ近似 (§9)。
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0 + f64::from(i) * 40.0, 96.0);
        }
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "2dw");
        assert_eq!(
            editor.document.leaf_count(),
            0,
            "出発点から2つ先まで、経路が通ったものすべて"
        );
    }

    #[test]
    fn 離れて置かれていれば_dwは次の1つだけを消す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 304.0);

        // どちらにも乗っていない位置から、1本目だけを通る
        editor.cursor = Point::new(0.0, 96.0);
        feed(&mut editor, "dw");
        assert_eq!(anchors(&editor), vec![anchor_of(296.0, 304.0)]);
    }

    // --- ヤンクとペースト (§4.1, §9) ---

    #[test]
    fn ヤンクしてカーソル位置に相対配置で貼る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);

        // 線の終点 (116,100) でヤンク
        editor.cursor = Point::new(112.0, 96.0);
        feed(&mut editor, "yy");
        assert_eq!(editor.document.leaf_count(), 1, "ヤンクは複製しない");

        // 別の場所へ移って貼ると、ヤンク時のカーソルからの相対位置が保たれる
        editor.cursor = Point::new(216.0, 296.0);
        feed(&mut editor, "p");
        assert_eq!(editor.document.leaf_count(), 2);
        assert_eq!(
            anchors(&editor),
            // 握った位置 (112,96) が (216,296) に来るので、始点は 16 手前
            vec![anchor_of(96.0, 96.0), Point::new(200.0, 296.0)]
        );
    }

    #[test]
    fn 大文字pは代表点をカーソルに合わせて貼る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        // 始点ではなく終点でヤンクしても、P の持ち手は代表点 (始点)
        editor.cursor = Point::new(112.0, 96.0);
        feed(&mut editor, "yy");

        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "P");
        assert_eq!(
            anchors(&editor),
            vec![anchor_of(96.0, 96.0), Point::new(400.0, 400.0)],
            "貼り先の始点がカーソルに来る"
        );
    }

    #[test]
    fn 始点でヤンクすると大文字小文字のpは一致する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        // w で飛ぶとカーソルは代表点 (始点) に載る
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "wyy");
        assert_eq!(editor.cursor(), anchor_of(96.0, 96.0));

        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "p");
        let by_p = anchors(&editor);
        feed(&mut editor, "u");
        feed(&mut editor, "P");
        assert_eq!(anchors(&editor), by_p);
    }

    #[test]
    fn 貼ったオブジェクトには新しいidが振られる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(112.0, 96.0);
        feed(&mut editor, "yyp");
        let ids: Vec<_> = editor.document.objects().map(|o| o.id).collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
    }

    #[test]
    fn 空のレジスタで貼るとエラーになる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "p");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.document.leaf_count(), 0);
    }

    #[test]
    fn 削除した内容も貼り直せる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(112.0, 96.0);
        // ヤンクしてから削除
        feed(&mut editor, "yyx");
        assert_eq!(editor.document.leaf_count(), 0);

        editor.cursor = Point::new(200.0, 200.0);
        feed(&mut editor, "P");
        assert_eq!(anchors(&editor), vec![Point::new(200.0, 200.0)]);
    }

    #[test]
    fn 凹形状でも代表点は図形の上にある() {
        // コの字 (右へ→下へ→左へ)。バウンディングボックス中心は空白部分に落ちるが、
        // 始点なら図形の上にあるので、飛んだ先でそのまま操作できる。
        let mut editor = editor_at(200.0, 200.0);
        feed(&mut editor, "i8l<Space>8j<Space>8h<Space><Esc>");

        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor(), Point::new(200.0, 200.0));
        assert_eq!(z_under_cursor(&editor), Some(0), "飛び先が図形の上にある");

        feed(&mut editor, "dd");
        assert_eq!(editor.document.leaf_count(), 0, "飛んだ先で削除できる");
    }

    // --- undo / redo (§3.1) ---

    #[test]
    fn uで直前の描画を取り消しctrlrでやり直す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        assert_eq!(editor.document.leaf_count(), 2);

        feed(&mut editor, "u");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)]);
        feed(&mut editor, "u");
        assert_eq!(editor.document.leaf_count(), 0);

        feed(&mut editor, "<C-r><C-r>");
        assert_eq!(editor.document.leaf_count(), 2);
    }

    #[test]
    fn 削除もundoで戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 200.0);
        feed(&mut editor, "x");
        assert_eq!(editor.document.leaf_count(), 1);

        feed(&mut editor, "u");
        assert_eq!(
            anchors(&editor),
            vec![anchor_of(96.0, 96.0), anchor_of(296.0, 200.0)],
            "並び順ごと戻る"
        );
    }

    #[test]
    fn ペーストもundoで戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(112.0, 96.0);
        feed(&mut editor, "yyp");
        assert_eq!(editor.document.leaf_count(), 2);
        feed(&mut editor, "u");
        assert_eq!(editor.document.leaf_count(), 1);
    }

    #[test]
    fn これ以上戻れないときは知らせる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "u");
        assert!(editor.message().is_some_and(|m| !m.is_error));
        feed(&mut editor, "<C-r>");
        assert!(editor.message().is_some());
    }

    #[test]
    fn undoで戻した状態から保存できる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        feed(&mut editor, "u");
        let svg = crate::svg::to_svg(&editor.document);
        assert!(!svg.contains("<path"), "取り消した線は書き出されない");
    }

    // --- ビジュアルモード (§4.3) ---

    #[test]
    fn vで通過したオブジェクトが選択に積まれる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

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
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v8j8k");
        assert_eq!(editor.selection().len(), 2, "積み上げ式なので減らない");
    }

    #[test]
    fn ctrl_vは矩形に完全に含まれるものだけ選ぶ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        draw_line_at(&mut editor, 96.0, 160.0); // (96,160)-(112,160)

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
        draw_line_at(&mut editor, 96.0, 96.0); // 幅16の線
        // 線の左半分しか覆わない矩形
        editor.cursor = Point::new(88.0, 88.0);
        feed(&mut editor, "<C-v>");
        feed(&mut editor, "2l2j");
        assert_eq!(editor.selection().len(), 0, "はみ出していれば選ばない");
    }

    #[test]
    fn ビジュアルモードのオペレータは即実行される() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v8jd");
        assert_eq!(editor.mode(), Mode::Normal, "実行後はノーマルへ戻る");
        assert_eq!(editor.document.leaf_count(), 0);
        assert!(editor.selection().is_empty());
    }

    #[test]
    fn オペレータの実行で選択が消費される() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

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
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(editor.selection().is_empty());
    }

    // --- 変形 (§4.1) ---

    #[test]
    fn mで掴んで動かしenterで確定する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "m"); // 暗黙の対象 (カーソル直下) を掴む
        feed(&mut editor, "5l2j");
        // 掴んでいる間はカーソルも一緒に動く
        assert_eq!(editor.cursor(), Point::new(136.0, 112.0));
        feed(&mut editor, "<CR>");
        assert_eq!(anchors(&editor), vec![Point::new(136.0, 112.0)]);
    }

    #[test]
    fn 変形動詞は目的語を待たずに始まる() {
        // s の直後にそのまま量を指定できる。オペレータだった頃は `+` が
        // 目的語として解釈されて破棄されていた (§9)。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 幅16
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "s10+");
        assert!(
            editor.transform_label().is_some(),
            "押した時点で変形が始まる"
        );
        feed(&mut editor, "<CR>");

        let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
        assert!((bounds.x1 - bounds.x0 - 17.6).abs() < 1e-6, "+10%");
    }

    #[test]
    fn 回転も直接量を指定できる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "r90l<CR>");

        let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
        assert!((bounds.y1 - 112.0).abs() < 1e-6, "始点を支点に真下へ倒れる");
    }

    #[test]
    fn 対象がなければ変形はエラーになる() {
        let mut editor = editor_at(400.0, 400.0);
        feed(&mut editor, "s");
        assert!(editor.transform_label().is_none());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn ビジュアルで選んでから変形できる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "v8j");
        assert_eq!(editor.selection().len(), 2);

        feed(&mut editor, "m4l<CR>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert_eq!(anchors(&editor)[0], Point::new(128.0, 96.0));
        assert_eq!(anchors(&editor)[1], Point::new(128.0, 160.0));
    }

    #[test]
    fn vの軌跡が記録され抜けると消える() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v");
        assert_eq!(editor.visual_trail(), [Point::new(96.0, 96.0)]);
        feed(&mut editor, "4l2j");
        assert_eq!(
            editor.visual_trail(),
            [
                Point::new(96.0, 96.0),
                Point::new(128.0, 96.0),
                Point::new(128.0, 112.0)
            ]
        );

        feed(&mut editor, "<Esc>");
        assert!(editor.visual_trail().is_empty());
    }

    #[test]
    fn 矩形選択では軌跡を描かない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "<C-v>4l2j");
        assert!(
            editor.visual_trail().is_empty(),
            "矩形そのものが見えるので不要"
        );
        assert!(editor.visual_rect().is_some());
    }

    #[test]
    fn 変形はescで確定する() {
        // 量を調整したあとはほぼ必ず残したいので、確定に余分な打鍵を要求しない。
        // ドローモードの ESC が「確定してノーマルへ」であるのとも揃う (§9)。
        for confirm in ["<Esc>", "<CR>"] {
            let mut editor = Editor::default();
            draw_line_at(&mut editor, 96.0, 96.0);
            editor.cursor = Point::new(96.0, 96.0);

            feed(&mut editor, &format!("m5l2j{confirm}"));
            assert_eq!(
                anchors(&editor),
                vec![anchor_of(136.0, 112.0)],
                "{confirm} で確定するはず"
            );
            assert_eq!(editor.cursor(), Point::new(136.0, 112.0), "カーソルも動く");
        }
    }

    #[test]
    fn 確定した変形はuで戻せる() {
        // ESC が確定になったぶん、取り消しは undo が引き受ける。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "m5l2j<Esc>u");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)], "形は元通り");
    }

    #[test]
    fn 変形中は他の編集を受け付けない() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "s50+");

        // undo は履歴とプレビューを食い違わせるので通さない
        feed(&mut editor, "u");
        assert_eq!(editor.document.leaf_count(), 2);
        assert!(editor.message().is_some_and(|m| m.is_error));

        // 削除も通さない
        feed(&mut editor, "x");
        assert_eq!(editor.document.leaf_count(), 2);

        // 別の変形動詞で上書きされない
        feed(&mut editor, "r");
        assert_eq!(
            editor.transform_label().as_deref(),
            Some("SCALE 150%, 150%")
        );

        // 量の指定と確定は通る
        feed(&mut editor, "50+<CR>");
        assert!(editor.transform_label().is_none());
        let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
        assert!(
            (bounds.x1 - bounds.x0 - 32.0).abs() < 1e-6,
            "+100% で幅が倍"
        );
    }

    #[test]
    fn 変形中に削除してもオブジェクトが失われない() {
        // 以前は x でプレビュー中のオブジェクトが消え、ESC でも戻らなかった。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "s50+x<Esc>");
        assert_eq!(editor.document.leaf_count(), 1);
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)], "形も元通り");
    }

    #[test]
    fn 変形はundoで戻せる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "m5l<CR>");
        assert_eq!(anchors(&editor), vec![Point::new(136.0, 96.0)]);

        feed(&mut editor, "u");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)]);
    }

    #[test]
    fn 小文字rはカーソルを支点に回す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // (96,96)-(112,96)
        // 始点にカーソルを置いて 90度回すと、線は下向きになる
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "r90l<CR>");

        let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
        assert!((bounds.x1 - 96.0).abs() < 1e-6, "支点の x に畳まれる");
        assert!((bounds.y1 - 112.0).abs() < 1e-6, "下へ伸びる");
    }

    #[test]
    fn 大文字rは対象の中心を支点に回す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 中心は (104,96)
        // カーソルを遠くに置いても、支点は対象の中心
        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "w"); // 選択のためカーソルを載せる
        feed(&mut editor, "R180l<CR>");

        // 180度回しても中心対称なので、位置は変わらない
        let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
        assert!((bounds.x0 - 96.0).abs() < 1e-6);
        assert!((bounds.x1 - 112.0).abs() < 1e-6);
    }

    #[test]
    fn プラスとマイナスで縦横まとめて拡大縮小する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 幅16
        editor.cursor = Point::new(96.0, 96.0);
        // 支点が始点なので、100% 増やすと幅が倍になる
        feed(&mut editor, "s100+<CR>");

        let bounds = editor.document.nth_leaf(0).unwrap().bounding_box();
        assert!((bounds.x1 - bounds.x0 - 32.0).abs() < 1e-6, "幅が倍");
    }

    /// パスの頂点がすべて有限か。
    fn all_finite(object: &Object) -> bool {
        let b = object.bounding_box();
        [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite())
    }

    #[test]
    fn 倍率は0を飛ばして負へ進む() {
        // ちょうど 0 には止まらず、+1% の次は -1%。0 で図形が潰れないようにする (§9)。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "S99h");
        assert_eq!(editor.transform_label().as_deref(), Some("SCALE 1%, 100%"));
        feed(&mut editor, "h");
        assert_eq!(editor.transform_label().as_deref(), Some("SCALE -1%, 100%"));
        feed(&mut editor, "l");
        assert_eq!(editor.transform_label().as_deref(), Some("SCALE 1%, 100%"));
        // 一度に跨いでも 0 のぶん1押し余分に進む: 1 - 300 = -299 → -300、100 - 300 → -201
        feed(&mut editor, "300-");
        assert_eq!(
            editor.transform_label().as_deref(),
            Some("SCALE -300%, -201%")
        );
        feed(&mut editor, "<Esc>");
        let object = editor.document.nth_leaf(0).unwrap();
        assert!(all_finite(object));
        assert!(object.bounding_box().width() > 0.0, "潰れていない");
    }

    /// 角の集合が一致するか (並び順は問わない)。
    fn same_corners(a: RotatedRect, b: RotatedRect) -> bool {
        let key = |p: &Point| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
        let (mut a, mut b) = (a.corners().to_vec(), b.corners().to_vec());
        a.sort_by_key(key);
        b.sort_by_key(key);
        a.iter().zip(&b).all(|(p, q)| (*p - *q).hypot() < 1e-6)
    }

    #[test]
    fn 負の倍率で反転しても矩形のままでundoで元通り() {
        let rect = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.5);
        let mut editor = editor_with_shapes(vec![Shape::Rect(rect)]);
        editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();

        // 100% から 199 押しで -100% (0 を1つ飛ばす)。中心を軸に左右反転。
        feed(&mut editor, "S199h");
        assert_eq!(
            editor.transform_label().as_deref(),
            Some("SCALE -100%, 100%")
        );
        feed(&mut editor, "<Esc>");
        let Shape::Rect(flipped) = editor.document.nth_leaf(0).unwrap().shape else {
            panic!("反転で矩形がパスへ降格した");
        };
        let center = rect.center().to_vec2();
        let mirror = Affine::translate(center)
            * Affine::scale_non_uniform(-1.0, 1.0)
            * Affine::translate(-center);
        let mut expected = rect;
        expected.rotation = -rect.rotation;
        // 鏡に映した矩形は、回転の向きを反転させた矩形と同じ形になる。
        assert!(same_corners(flipped, expected));
        assert!(same_corners(
            flipped,
            RotatedRect::new(rect.rect, rect.rotation)
                .transformed(mirror)
                .unwrap()
        ));

        feed(&mut editor, "u");
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().shape,
            Shape::Rect(rect)
        );
    }

    #[test]
    fn 負の倍率で反転しても楕円のまま() {
        let ellipse = Ellipse::new(Point::new(200.0, 200.0), Vec2::new(48.0, 24.0), 0.5);
        let mut editor = editor_with_shapes(vec![Shape::Ellipse(ellipse)]);
        editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();

        feed(&mut editor, "S199h<Esc>");
        let Shape::Ellipse(flipped) = editor.document.nth_leaf(0).unwrap().shape else {
            panic!("反転で楕円でなくなった");
        };
        let (radii, rotation) = flipped.radii_and_rotation();
        assert!((radii - Vec2::new(48.0, 24.0)).hypot() < 1e-9);
        // 回転の向きが反転する (半回転ぶんの違いは同じ楕円)。
        let diff = (rotation + 0.5).rem_euclid(std::f64::consts::PI);
        assert!(
            diff < 1e-9 || std::f64::consts::PI - diff < 1e-9,
            "{rotation}"
        );
        assert!((flipped.center() - ellipse.center()).hypot() < 1e-9);

        feed(&mut editor, "u");
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().shape,
            Shape::Ellipse(ellipse)
        );
    }

    #[test]
    fn 反転した図形はsvgの往復でも図形のまま() {
        let rect = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.5);
        let ellipse = Ellipse::new(Point::new(400.0, 300.0), Vec2::new(48.0, 24.0), 0.3);
        let mut editor = editor_with_shapes(vec![Shape::Rect(rect), Shape::Ellipse(ellipse)]);
        editor.cursor = Point::new(40.0, 40.0);
        feed(&mut editor, "<C-v>G$:scale -100%<CR>"); // 両軸を反転
        feed(&mut editor, "gv:set gridwidth=8<CR>");
        editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();
        feed(&mut editor, "S199k<Esc>"); // 矩形を上下にも反転

        let path = std::env::temp_dir().join(format!("vink-mirror-{}.svg", std::process::id()));
        feed(&mut editor, &format!(":w {}<CR>", path.display()));
        let svg = std::fs::read_to_string(&path).unwrap();
        assert!(svg.contains("<rect"), "{svg}");
        assert!(svg.contains("<ellipse"), "{svg}");
        assert!(!svg.contains("<path"), "{svg}");

        let reread = crate::svg::read_file(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let before: Vec<Shape> = editor.document.objects().map(|o| o.shape.clone()).collect();
        let after: Vec<Shape> = reread.document.objects().map(|o| o.shape.clone()).collect();
        match (&before[0], &after[0]) {
            (Shape::Rect(a), Shape::Rect(b)) => assert!(same_corners(*a, *b)),
            other => panic!("矩形のまま往復しない: {other:?}"),
        }
        match (&before[1], &after[1]) {
            (Shape::Ellipse(a), Shape::Ellipse(b)) => {
                let ((ra, _), (rb, _)) = (a.radii_and_rotation(), b.radii_and_rotation());
                assert!((ra - rb).hypot() < 1e-6);
                assert!((a.center() - b.center()).hypot() < 1e-6);
            }
            other => panic!("楕円のまま往復しない: {other:?}"),
        }
    }

    #[test]
    fn scaleに0は渡せず負は受け付ける() {
        let rect = Rect::new(96.0, 96.0, 160.0, 128.0);
        let mut editor = editor_with_shapes(vec![Shape::rect(rect)]);
        editor.cursor = Point::new(96.0, 96.0);
        for zero in [":scale 0<CR>", ":scale 0%<CR>"] {
            feed(&mut editor, zero);
            assert!(editor.message().is_some_and(|m| m.is_error), "{zero}");
        }
        assert!(!editor.is_modified());

        feed(&mut editor, ":scale -50%<CR>");
        assert!(editor.message().is_none_or(|m| !m.is_error));
        let Shape::Rect(scaled) = editor.document.nth_leaf(0).unwrap().shape else {
            panic!("矩形のまま残らない");
        };
        assert!((scaled.rect.width() - 32.0).abs() < 1e-9);
        assert!(
            (scaled.center() - rect.center()).hypot() < 1e-9,
            "中心を軸に縮む"
        );
    }

    #[test]
    fn 潰すほど縮めてもundoで元に戻りnanにならない() {
        // 逆行列で戻していた頃は、倍率 0 の変形を undo すると座標が NaN になった。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        let before = editor.document.nth_leaf(0).unwrap().clone();

        feed(&mut editor, "S100h<Esc>u");
        let after = editor.document.nth_leaf(0).unwrap();
        assert!(all_finite(after));
        assert_eq!(after.shape, before.shape, "形はビット単位で元通り");
    }

    #[test]
    fn 降格した矩形もundoで矩形に戻る() {
        // 回転した矩形を軸ごとに拡大するとせん断が入り、パスへ降格する。
        // 逆行列で戻していた頃は、undo してもパスのままだった。
        let rect = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.5);
        let mut editor = editor_with_shapes(vec![Shape::Rect(rect)]);
        editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();

        feed(&mut editor, "S50l<Esc>");
        assert!(
            matches!(editor.document.nth_leaf(0).unwrap().shape, Shape::Path(_)),
            "前提: 非一様な拡大で降格する"
        );
        feed(&mut editor, "u");
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().shape,
            Shape::Rect(rect)
        );
    }

    #[test]
    fn 変形のプレビューはドキュメントを書き換えない() {
        let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "m5l");
        // ドキュメントは変形前のまま
        assert_eq!(anchors(&editor), vec![Point::new(96.0, 96.0)]);
        // 描画にはプレビューの姿が出る
        let shown: Vec<Point> = editor.visible_leaves().map(|leaf| leaf.anchor()).collect();
        assert_eq!(shown, vec![Point::new(136.0, 96.0)]);
        assert!(!editor.is_modified(), "確定するまで未保存にならない");

        feed(&mut editor, "<Esc>");
        assert_eq!(anchors(&editor), vec![Point::new(136.0, 96.0)]);
        let shown: Vec<Point> = editor.visible_leaves().map(|leaf| leaf.anchor()).collect();
        assert_eq!(shown, anchors(&editor), "確定後はドキュメントと一致する");
        assert!(editor.is_modified());
    }

    #[test]
    fn 量を指定せずに確定しても未保存にならない() {
        // 以前はプレビューがドキュメントを書き換えて変更の旗を立てていたので、
        // `m<Esc>` だけで `:q` が拒否された。
        for keys in ["m<Esc>", "s<Esc>", "m5l5h<Esc>", "r10l10h<Esc>"] {
            let mut editor =
                editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
            editor.cursor = Point::new(96.0, 96.0);
            feed(&mut editor, keys);
            assert!(!editor.is_modified(), "{keys} で未保存になった");
            feed(&mut editor, ":q<CR>");
            assert!(editor.should_quit(), "{keys} のあと :q が拒否された");
        }
    }

    #[test]
    fn undoで保存した時点へ戻れば未保存ではなくなる() {
        let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0))]);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "m5l<Esc>");
        assert!(editor.is_modified());
        feed(&mut editor, "u");
        assert!(!editor.is_modified());
    }

    #[test]
    fn 変形中のエラーは確定の仕方を案内する() {
        // ESC で確定、取り消しは u (M7)。古い案内 (Enter で確定、ESC で取消) を出さない。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "s50+x");
        let message = editor.message().expect("エラーが出る");
        assert!(message.is_error);
        assert!(message.text.contains("ESC to confirm"), "{}", message.text);
        assert!(!message.text.contains("cancel"), "{}", message.text);
    }

    // --- ドットリピート (§4.1) ---

    #[test]
    fn ドットで削除を別のオブジェクトに繰り返す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 304.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "dd");
        assert_eq!(editor.document.leaf_count(), 1);

        // 別のオブジェクトへ移って `.` を押すと、そちらが対象になる
        editor.cursor = Point::new(96.0, 304.0);
        feed(&mut editor, ".");
        assert_eq!(editor.document.leaf_count(), 0);
    }

    #[test]
    fn ドットで変形を繰り返す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0); // 幅16
        draw_line_at(&mut editor, 96.0, 304.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "s100+<CR>");
        let first = editor.document.nth_leaf(0).unwrap().bounding_box();
        assert!((first.x1 - first.x0 - 32.0).abs() < 1e-6);

        editor.cursor = Point::new(96.0, 304.0);
        feed(&mut editor, ".");
        let second = editor.document.nth_leaf(1).unwrap().bounding_box();
        assert!(
            (second.x1 - second.x0 - 32.0).abs() < 1e-6,
            "同じ倍率が効く"
        );
    }

    #[test]
    fn ドットでペーストを繰り返す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "yy");

        editor.cursor = Point::new(200.0, 200.0);
        feed(&mut editor, "P");
        editor.cursor = Point::new(300.0, 300.0);
        feed(&mut editor, ".");
        assert_eq!(editor.document.leaf_count(), 3);
        assert_eq!(anchors(&editor)[2], Point::new(300.0, 300.0));
    }

    #[test]
    fn ドットはヤンクを繰り返さない() {
        // ヤンクはドキュメントを変えないので編集ではない (vim と同じ)。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 304.0);

        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "dd");
        assert_eq!(editor.document.leaf_count(), 1);

        // 2本目をヤンクしても、直前の編集は `dd` のまま
        editor.cursor = Point::new(96.0, 304.0);
        feed(&mut editor, "yy");
        feed(&mut editor, ".");
        assert_eq!(editor.document.leaf_count(), 0, "dd が繰り返された");
    }

    #[test]
    fn 繰り返す編集がなければエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, ".");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn ドットの再生では直前の編集が入れ替わらない() {
        let mut editor = Editor::default();
        for i in 0..3 {
            draw_line_at(&mut editor, 96.0, 96.0 + f64::from(i) * 200.0);
        }
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "dd");

        // 何度押しても `dd` が繰り返される
        editor.cursor = Point::new(96.0, 296.0);
        feed(&mut editor, ".");
        editor.cursor = Point::new(96.0, 496.0);
        feed(&mut editor, ".");
        assert_eq!(editor.document.leaf_count(), 0);
    }

    // --- ヒントジャンプ (§4.1) ---

    #[test]
    fn fでオブジェクトへ飛ぶ() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 304.0);
        editor.cursor = Point::new(0.0, 0.0);

        feed(&mut editor, "f");
        assert_eq!(editor.hints().unwrap().hints.len(), 2);
        // 2個なので1文字ラベル。2つ目を選ぶ。
        let second = editor.hints().unwrap().hints[1].label.clone();
        feed(&mut editor, &second);
        assert!(editor.hints().is_none());
        assert_eq!(editor.cursor(), anchor_of(296.0, 304.0));
    }

    #[test]
    fn オブジェクトがなければfはエラー() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "f");
        assert!(editor.hints().is_none());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn escでヒントを取り消す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(0.0, 0.0);

        feed(&mut editor, "f");
        assert!(editor.hints().is_some());
        feed(&mut editor, "<Esc>");
        assert!(editor.hints().is_none());
        assert_eq!(editor.cursor(), Point::new(0.0, 0.0), "カーソルは動かない");
    }

    #[test]
    fn ビジュアルモードのfは選択に追加する() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 304.0);
        editor.cursor = Point::new(0.0, 0.0);

        feed(&mut editor, "v");
        assert_eq!(editor.selection().len(), 0);
        feed(&mut editor, "f");
        let second = editor.hints().unwrap().hints[1].label.clone();
        feed(&mut editor, &second);

        assert_eq!(editor.selection().len(), 1, "飛ばずに選択へ入る");
        assert_eq!(editor.cursor(), Point::new(0.0, 0.0), "カーソルは動かない");
        assert_eq!(editor.mode(), Mode::Visual);
    }

    #[test]
    fn ヒント中の他の打鍵は取り消しになる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        feed(&mut editor, "f");
        // ラベルにならない打鍵
        feed(&mut editor, "1");
        assert!(editor.hints().is_none());
    }

    #[test]
    fn ドローモードのfで飛んだ先から線を繋げる() {
        // モーションはどのモードでも同じ (§4.1)。作図中に `f` で既存の図形へ飛び、
        // そこで `Space` を打てば、その代表点に線が繋がる。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 296.0, 304.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "i");
        feed(&mut editor, "f");
        let label = editor.hints().unwrap().hints[0].label.clone();
        feed(&mut editor, &label);
        assert_eq!(editor.mode(), Mode::Draw, "ドローモードのまま");
        assert_eq!(editor.cursor(), anchor_of(296.0, 304.0));
        feed(&mut editor, "<Space><Esc>");

        assert_eq!(
            object_path(&editor, 1),
            vec![
                PathEl::MoveTo(Point::new(96.0, 96.0)),
                PathEl::LineTo(anchor_of(296.0, 304.0)),
            ]
        );
    }

    // --- モードと暗黙の対象 (§3.2, §4) ---

    #[test]
    fn ビジュアルからコロンで選択を保ってコマンドラインへ入る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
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
    fn ビジュアルから数値指定変形を選択集合へ当てる() {
        // 以前は `:` でビジュアルを抜けると選択が消え、選択集合への分岐に届かなかった。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v8j:move 32 0<CR>");
        assert_eq!(
            anchors(&editor),
            vec![Point::new(128.0, 96.0), Point::new(128.0, 160.0)]
        );
        feed(&mut editor, "u");
        assert_eq!(
            anchors(&editor),
            vec![Point::new(96.0, 96.0), Point::new(96.0, 160.0)],
            "まとめて1つの undo 単位"
        );
    }

    #[test]
    fn コマンドラインをescで抜けると選択を保ってビジュアルへ戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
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
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v:fill red<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Visual, "打ち直せるように戻る");
        assert_eq!(editor.selection().len(), 1);
    }

    #[test]
    fn 空の選択はカーソル直下に落ちない() {
        // 以前は何も囲まない `<C-v>` で `d` を押すと、カーソル直下が消えた。
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "<C-v>d");
        assert_eq!(editor.document.leaf_count(), 1, "消えない");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Visual, "エラーなら何も変えない");

        for keys in ["m", "y", ":fill #ff0000<CR>", ":rotate 10<CR>"] {
            feed(&mut editor, &format!("<Esc><C-v>{keys}"));
            assert!(editor.message().is_some_and(|m| m.is_error), "{keys}");
            assert_eq!(editor.mode(), Mode::Visual, "{keys}");
            assert_eq!(editor.document.nth_leaf(0).unwrap().style, Style::default());
        }
    }

    #[test]
    fn 対象が無ければどの操作もエラーになる() {
        // 以前は m はエラー、x と dd は無反応、:fill はペンへ切り替わり、と割れていた。
        for keys in [
            "x",
            "dd",
            "yy",
            "dw",
            "m",
            "s",
            "R",
            ":fill #ff0000<CR>",
            ":stroke #ff0000<CR>",
            ":move 8 8<CR>",
        ] {
            let mut editor = editor_at(400.0, 400.0);
            feed(&mut editor, keys);
            assert!(
                editor.message().is_some_and(|m| m.is_error),
                "{keys} がエラーにならない"
            );
            assert_eq!(editor.mode(), Mode::Normal, "{keys}");
        }
    }

    #[test]
    fn 変形中は変形モードにいる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v");
        feed(&mut editor, "r");
        assert_eq!(editor.mode(), Mode::Transform);
        assert!(
            editor.selection().is_empty(),
            "掴んだ時点で選択は消費される"
        );
        feed(&mut editor, "<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        feed(&mut editor, "gv");
        assert_eq!(editor.selection().len(), 1);
    }

    #[test]
    fn ヒント中も下のビジュアルは保たれる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 296.0, 304.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "vf");
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection().len(), 1);
        feed(&mut editor, "<Esc>");
        assert_eq!(editor.mode(), Mode::Visual, "ESC はヒントだけを取り消す");
        assert_eq!(editor.selection().len(), 1);
    }

    // --- 選択の復元 (§4.3 の `gv`) ---

    #[test]
    fn gvで直前の選択を戻す() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);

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
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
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
        draw_line_at(&mut editor, 96.0, 96.0);
        draw_line_at(&mut editor, 96.0, 160.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v8jd");
        assert_eq!(editor.document.leaf_count(), 0);
        feed(&mut editor, "gv");
        assert!(editor.selection().is_empty());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn 選択したことがなければgvはエラー() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "gv");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Normal);
    }

    // --- スタイル指定 (§4.4) ---

    #[test]
    fn ペンはsetで変え以後に描くものへ効く() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, ":set stroke=#ff0000<CR>:set strokewidth=4<CR>");
        feed(&mut editor, ":set fill=#00ff00<CR>");
        assert_eq!(
            editor.default_style.stroke,
            Some(Color::from_rgb8(255, 0, 0))
        );
        assert_eq!(editor.default_style.stroke_width, 4.0);
        assert_eq!(editor.default_style.fill, Some(Color::from_rgb8(0, 255, 0)));
        assert!(!editor.is_modified(), "ペンはドキュメントの編集ではない");

        // 以後に描くものへ効く
        feed(&mut editor, "il<Space><Esc>");
        let style = editor.document.nth_leaf(0).unwrap().style;
        assert_eq!(style.stroke, Some(Color::from_rgb8(255, 0, 0)));
        assert_eq!(style.stroke_width, 4.0);
        assert_eq!(style.fill, Some(Color::from_rgb8(0, 255, 0)));

        feed(&mut editor, ":set fill=none<CR>");
        assert_eq!(editor.default_style.fill, None);
    }

    #[test]
    fn ペンを変えても描いたばかりの図形は変わらない() {
        // 描いた直後はカーソルが図形の上にある。`:fill` がペンを兼ねていた頃は、
        // 次の色のつもりで描いたばかりの図形を塗り替えていた (§9)。
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "i2l<Space><Esc>");
        feed(&mut editor, ":set stroke=#ff0000<CR>");
        assert_eq!(editor.document.nth_leaf(0).unwrap().style, Style::default());
    }

    #[test]
    fn 対象がなければfillとstrokeはエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        for command in [":stroke #ff0000 4<CR>", ":fill #00ff00<CR>"] {
            feed(&mut editor, command);
            assert!(editor.message().is_some_and(|m| m.is_error), "{command}");
        }
        assert_eq!(editor.default_style, Style::default(), "ペンには落ちない");
    }

    #[test]
    fn 線もnoneで無しにできる() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, ":set stroke=none<CR>");
        assert_eq!(editor.default_style.stroke, None);
        feed(
            &mut editor,
            ":set fill=#ff0000<CR>i2l2j<Space>R2l2j<Space><Esc>",
        );
        assert_eq!(editor.document.nth_leaf(0).unwrap().style.stroke, None);
        // 既にあるものは :stroke で。色を戻せば線が付く。
        feed(&mut editor, "gg0w:stroke #00ff00 3<CR>");
        let style = editor.document.nth_leaf(0).unwrap().style;
        assert_eq!(style.stroke, Some(Color::from_rgb8(0, 255, 0)));
        assert_eq!(style.stroke_width, 3.0);
        feed(&mut editor, ":stroke none<CR>");
        assert_eq!(editor.document.nth_leaf(0).unwrap().style.stroke, None);
    }

    #[test]
    fn ペンの不正な値はエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        for bad in [
            ":set fill=red<CR>",
            ":set stroke=red<CR>",
            ":set strokewidth=0<CR>",
            ":set strokewidth=abc<CR>",
        ] {
            feed(&mut editor, bad);
            assert!(editor.message().is_some_and(|m| m.is_error), "{bad}");
        }
        assert_eq!(editor.default_style, Style::default());
    }

    #[test]
    fn 選択したオブジェクトのスタイルを変える() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, ":fill #00ff00<CR>");
        let style = editor.document.nth_leaf(0).unwrap().style;
        assert_eq!(style.fill, Some(Color::from_rgb8(0, 255, 0)));
        // 既定は変わらない
        assert_eq!(editor.default_style.fill, None);
    }

    #[test]
    fn スタイル変更はundoで戻る() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        let before = editor.document.nth_leaf(0).unwrap().style;

        feed(&mut editor, ":stroke #123456<CR>");
        assert_ne!(editor.document.nth_leaf(0).unwrap().style, before);
        feed(&mut editor, "u");
        assert_eq!(editor.document.nth_leaf(0).unwrap().style, before);
    }

    #[test]
    fn 複数の対象には指定した属性だけを当てる() {
        // 以前は先頭の対象のスタイルに変更を当てた1つの値を全員に配っていたので、
        // 線の色だけ変えたつもりで線幅も塗りも揃ってしまった。
        let mut editor = editor_with_shapes(vec![
            Shape::rect(Rect::new(96.0, 96.0, 160.0, 160.0)),
            Shape::rect(Rect::new(296.0, 96.0, 360.0, 160.0)),
        ]);
        let thick_filled = Object {
            style: Style {
                stroke_width: 6.0,
                fill: Some(Color::from_rgb8(0, 0, 255)),
                ..Style::default()
            },
            ..editor.document.nth_leaf(1).unwrap().clone()
        };
        editor.document.replace_object(&thick_filled);

        // 2つを矩形で囲み、選択を持ったままコマンドラインへ入る。
        editor.cursor = Point::new(88.0, 88.0);
        feed(&mut editor, "<C-v>35l10j");
        assert_eq!(editor.selection().len(), 2);
        feed(&mut editor, ":stroke #ff0000<CR>");
        let styles: Vec<Style> = editor.document.objects().map(|o| o.style).collect();
        let red = Color::from_rgb8(255, 0, 0);
        assert_eq!(styles[0].stroke, Some(red));
        assert_eq!(styles[1].stroke, Some(red));
        assert_eq!(styles[0].stroke_width, 2.0, "線幅は各自のまま");
        assert_eq!(styles[1].stroke_width, 6.0, "線幅は各自のまま");
        assert_eq!(styles[0].fill, None, "塗りは各自のまま");
        assert_eq!(
            styles[1].fill,
            Some(Color::from_rgb8(0, 0, 255)),
            "塗りは各自のまま"
        );

        // 塗りだけを変えれば、線は各自のまま
        feed(&mut editor, "gv:fill #00ff00<CR>");
        let styles: Vec<Style> = editor.document.objects().map(|o| o.style).collect();
        assert_eq!(styles[1].stroke_width, 6.0);
        assert!(
            styles
                .iter()
                .all(|s| s.fill == Some(Color::from_rgb8(0, 255, 0)))
        );

        // undo で各自の元の値へ戻る
        feed(&mut editor, "uu");
        let styles: Vec<Style> = editor.document.objects().map(|o| o.style).collect();
        assert_eq!(styles[0], Style::default());
        assert_eq!(styles[1], thick_filled.style);
    }

    #[test]
    fn 塗りなしを指定できる() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, ":fill #00ff00<CR>");
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, ":fill none<CR>");
        assert_eq!(editor.document.nth_leaf(0).unwrap().style.fill, None);
    }

    #[test]
    fn 不正な色はエラーになる() {
        let mut editor = editor_at(96.0, 96.0);
        for bad in [":fill #xyz<CR>", ":stroke red<CR>", ":stroke #12345<CR>"] {
            feed(&mut editor, bad);
            assert!(editor.message().is_some_and(|m| m.is_error), "{bad}");
        }
    }

    #[test]
    fn 色の指定を読める() {
        assert_eq!(parse_color("#000000"), Some(Color::BLACK));
        assert_eq!(
            parse_color("#12abFF"),
            Some(Color::from_rgb8(0x12, 0xab, 0xff))
        );
        assert_eq!(parse_color("123456"), None, "# が要る");
        assert_eq!(parse_color("#1234567"), None, "桁が多い");
    }

    // --- 相対目盛り (§6) ---

    #[test]
    fn setで相対目盛りを切り替える() {
        let mut editor = Editor::default();
        assert!(!editor.relative_ruler, "既定では出さない");

        feed(&mut editor, ":set ruler<CR>");
        assert!(editor.relative_ruler);
        feed(&mut editor, ":set noruler<CR>");
        assert!(!editor.relative_ruler);
    }

    #[test]
    fn 知らない設定はエラーになる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set nosuch<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    // --- マクロ (§4.1) ---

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
        draw_line_at(&mut editor, 96.0, 96.0);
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
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn レジスタ名にならない打鍵は弾く() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "q<Esc>");
        assert_eq!(editor.recording_register(), None);
        assert!(editor.message().is_some_and(|m| m.is_error));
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

    // --- コマンドラインモード (§4.4) ---

    #[test]
    fn setでグリッド幅を変えられる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set gridwidth=16<CR>");
        assert_eq!(editor.grid, 16.0);
        feed(&mut editor, "l");
        assert_eq!(editor.cursor().x % 16.0, 0.0);

        feed(&mut editor, ":set gridwidth=0<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.grid, 16.0, "不正な値では変えない");
    }

    #[test]
    fn resizeでキャンバスを変えundoで戻せる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":resize 400x300<CR>");
        assert_eq!(editor.document.canvas, Size::new(400.0, 300.0));
        feed(&mut editor, "u");
        assert_eq!(editor.document.canvas, DEFAULT_CANVAS);
    }

    #[test]
    fn コマンドラインからの数値指定変形() {
        let mut editor = Editor::default();
        draw_line_at(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, ":move 40 16<CR>");
        assert_eq!(anchors(&editor), vec![Point::new(136.0, 112.0)]);

        feed(&mut editor, "u");
        assert_eq!(anchors(&editor), vec![anchor_of(96.0, 96.0)]);
    }

    #[test]
    fn 対象がなければ数値指定変形はエラーになる() {
        let mut editor = editor_at(400.0, 400.0);
        feed(&mut editor, ":move 8 8<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn コロンでコマンドラインに入り文字が溜まる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w foo.svg");
        assert_eq!(editor.mode(), Mode::Command);
        assert_eq!(editor.command_line(), "w foo.svg");
    }

    #[test]
    fn escでコマンドラインを破棄する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w foo<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert_eq!(editor.command_line(), "");
    }

    #[test]
    fn 空でbackspaceを押すとコマンドラインを抜ける() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w<BS><BS>");
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn 未知のコマンドはエラーを出す() {
        let mut editor = Editor::default();
        feed(&mut editor, ":nosuch<CR>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn 保存先未指定のwはエラーになる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn qは未保存の変更があると拒否する() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, ":q<CR>");
        assert!(!editor.should_quit());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn q強制は未保存でも終了する() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, ":q!<CR>");
        assert!(editor.should_quit());
    }

    #[test]
    fn 変更がなければqで終了する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":q<CR>");
        assert!(editor.should_quit());
    }

    #[test]
    fn wでsvgを書き出し保存先を覚える() {
        let path = std::env::temp_dir().join(format!("vink-w-{}.svg", std::process::id()));
        let _ = std::fs::remove_file(&path);

        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, &format!(":w {}<CR>", path.display()));

        assert!(editor.message().is_some_and(|m| !m.is_error));
        assert!(!editor.is_modified());
        assert_eq!(editor.document.file.as_deref(), Some(path.as_path()));

        let svg = std::fs::read_to_string(&path).unwrap();
        assert!(svg.contains("<path d=\"M80,80 L88,80 L96,80\""), "{svg}");

        // 2回目は引数なしで同じ場所に書ける
        feed(&mut editor, "il<Space><Esc>");
        feed(&mut editor, ":w<CR>");
        assert!(editor.message().is_some_and(|m| !m.is_error));
        assert_eq!(
            std::fs::read_to_string(&path)
                .unwrap()
                .matches("<path")
                .count(),
            2
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn wqは保存してから終了する() {
        let path = std::env::temp_dir().join(format!("vink-wq-{}.svg", std::process::id()));
        let _ = std::fs::remove_file(&path);

        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, &format!(":wq {}<CR>", path.display()));
        assert!(editor.should_quit());
        assert!(path.exists());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 書き出しに失敗したらwqでも終了しない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        // 存在しないディレクトリの下には書けない
        feed(&mut editor, ":wq /nonexistent-dir-for-vink/out.svg<CR>");
        assert!(!editor.should_quit());
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn 別の既存ファイルへのwは拒否して中身を変えない() {
        let path = std::env::temp_dir().join(format!("vink-w-existing-{}.svg", std::process::id()));
        let original = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
        std::fs::write(&path, original).unwrap();

        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, &format!(":w {}<CR>", path.display()));

        let message = editor.message().expect("エラーが出る");
        assert!(message.is_error);
        assert_eq!(message.text, "file exists: use :w! to overwrite");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert_eq!(editor.document.file, None, "保存先を覚えない");
        assert!(editor.is_modified(), "未保存のまま");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 感嘆符付きのwは既存ファイルを上書きする() {
        for (command, quits) in [("w!", false), ("wq!", true), ("x!", true)] {
            let path = std::env::temp_dir().join(format!(
                "vink-w-force-{}-{}.svg",
                command.trim_end_matches('!'),
                std::process::id()
            ));
            std::fs::write(&path, "old").unwrap();

            let mut editor = editor_at(80.0, 80.0);
            feed(&mut editor, "il<Space>l<Space><Esc>");
            feed(&mut editor, &format!(":{} {}<CR>", command, path.display()));

            assert!(
                editor.message().is_some_and(|m| !m.is_error),
                "{command}: {:?}",
                editor.message()
            );
            assert!(
                std::fs::read_to_string(&path).unwrap().contains("<path"),
                "{command}"
            );
            assert_eq!(editor.should_quit(), quits, "{command}");
            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn 別の既存ファイルへのwqとxは拒否して終了しない() {
        for command in ["wq", "x"] {
            let path = std::env::temp_dir().join(format!(
                "vink-w-reject-{}-{}.svg",
                command,
                std::process::id()
            ));
            std::fs::write(&path, "old").unwrap();

            let mut editor = editor_at(80.0, 80.0);
            feed(&mut editor, "il<Space>l<Space><Esc>");
            feed(&mut editor, &format!(":{} {}<CR>", command, path.display()));

            assert!(!editor.should_quit(), "{command}");
            let message = editor.message().expect("エラーが出る");
            assert!(message.is_error);
            assert_eq!(message.text, "file exists: use :w! to overwrite");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn 開いているのと同じファイルと新しい名前へはwで書ける() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("vink-w-same-{}.svg", std::process::id()));
        std::fs::write(
            &path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path d="M0,0 L10,10" stroke="#000000"/></svg>"##,
        )
        .unwrap();

        let mut editor = Editor::default();
        feed(&mut editor, &format!(":e {}<CR>", path.display()));
        assert!(
            editor.message().is_some_and(|m| !m.is_error),
            "{:?}",
            editor.message()
        );

        // 引数なしの :w は開いているファイルへ書く。
        feed(&mut editor, ":w<CR>");
        assert!(
            editor.message().is_some_and(|m| !m.is_error),
            "{:?}",
            editor.message()
        );

        // ./ を挟んでも同じファイル。
        let dotted = dir.join(".").join(path.file_name().unwrap());
        feed(&mut editor, &format!(":w {}<CR>", dotted.display()));
        assert!(
            editor.message().is_some_and(|m| !m.is_error),
            "{:?}",
            editor.message()
        );

        // 新しい名前へは上書きの確認を出さない。
        let fresh = dir.join(format!("vink-w-fresh-{}.svg", std::process::id()));
        let _ = std::fs::remove_file(&fresh);
        feed(&mut editor, &format!(":w {}<CR>", fresh.display()));
        assert!(
            editor.message().is_some_and(|m| !m.is_error),
            "{:?}",
            editor.message()
        );
        assert!(fresh.exists());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&fresh);
    }

    #[test]
    fn eは飛ばした要素の数を知らせる() {
        let path = std::env::temp_dir().join(format!("vink-e-skip-{}.svg", std::process::id()));
        std::fs::write(
            &path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <use href="#a"/>
                 <defs><linearGradient id="g"/></defs>
                 <path d="M0,0 L10,10" stroke="#000000"/>
               </svg>"##,
        )
        .unwrap();

        let mut editor = Editor::default();
        feed(&mut editor, &format!(":e {}<CR>", path.display()));
        let message = editor.message().expect("知らせが出る");
        assert!(!message.is_error, "{}", message.text);
        assert_eq!(
            message.text,
            format!("read 1 object(s), 2 element(s) skipped: {}", path.display())
        );

        // 飛ばしたものが無ければ今までどおり。
        let clean = std::env::temp_dir().join(format!("vink-e-clean-{}.svg", std::process::id()));
        std::fs::write(
            &clean,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <path d="M0,0 L10,10" stroke="#000000"/>
               </svg>"##,
        )
        .unwrap();
        feed(&mut editor, &format!(":e {}<CR>", clean.display()));
        let message = editor.message().expect("知らせが出る");
        assert_eq!(
            message.text,
            format!("read 1 object(s): {}", clean.display())
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&clean);
    }
}

#[cfg(test)]
mod close_tests {
    //! ウィンドウを閉じる操作 (§6)。
    use super::basics::{editor_at, editor_with_shapes, feed};
    use super::*;
    use crate::document::Text;
    use kurbo::Rect;

    const CLOSE_ERROR: &str = "unsaved changes: close again to discard, :wq to save";

    #[test]
    fn 変更がなければ閉じる操作は1回で通る() {
        let mut editor = Editor::default();
        assert!(editor.request_close());
    }

    #[test]
    fn 未保存の変更は1回目で止まり2回目で通る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        assert!(!editor.request_close());
        let message = editor.message().expect("エラーが出る");
        assert!(message.is_error);
        assert_eq!(message.text, CLOSE_ERROR);
        assert!(editor.request_close());
    }

    #[test]
    fn 閉じる操作のあいだに打鍵があれば数え直す() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        assert!(!editor.request_close());
        feed(&mut editor, "h");
        assert!(!editor.request_close(), "打鍵で数え直す");
        assert!(editor.request_close());
    }

    #[test]
    fn 閉じる操作のあいだに文字入力があれば数え直す() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "t");
        editor.feed_text("あ");
        assert!(!editor.request_close());
        editor.feed_text("い");
        assert!(!editor.request_close(), "文字入力で数え直す");
        assert!(editor.request_close());
    }

    #[test]
    fn マクロ再生の途中の打鍵では閉じる操作を数え直さない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "qahq");
        feed(&mut editor, "il<Space>l<Space><Esc>");
        assert!(!editor.request_close());
        editor
            .run(Action::PlayMacro {
                register: 'a',
                count: 1,
            })
            .unwrap();
        assert!(editor.request_close(), "再生の打鍵では数え直さない");
    }

    #[test]
    fn 保存したあとは閉じる操作が1回で通る() {
        let path = std::env::temp_dir().join(format!("vink-close-w-{}.svg", std::process::id()));
        let _ = std::fs::remove_file(&path);

        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>");
        feed(&mut editor, &format!(":w {}<CR>", path.display()));
        assert!(editor.request_close());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ドローで点を打っていなければ閉じる操作は通る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i");
        assert_eq!(editor.mode(), Mode::Draw);
        assert!(editor.request_close());
    }

    #[test]
    fn ドローで点を打っていれば閉じる操作は止まりモードを保つ() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i2l<Space>");
        assert!(!editor.request_close());
        assert_eq!(editor.mode(), Mode::Draw);
        assert_eq!(editor.draw().unwrap().points.len(), 2);
        assert!(editor.request_close());
    }

    #[test]
    fn テキストで打っていなければ閉じる操作は通る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "t");
        assert_eq!(editor.mode(), Mode::Text);
        assert!(editor.request_close());
    }

    #[test]
    fn テキストで打った字があれば閉じる操作は止まりモードを保つ() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "tab");
        assert!(!editor.request_close());
        assert_eq!(editor.mode(), Mode::Text);
        assert!(editor.request_close());
    }

    #[test]
    fn 既存の文字は本文が変わったときだけ閉じる操作を止める() {
        let text = Text::at(
            Point::new(80.0, 80.0),
            "abc".to_owned(),
            crate::text::BUNDLED_FAMILY.to_owned(),
            crate::text::DEFAULT_SIZE,
        );
        let mut editor = editor_with_shapes(vec![Shape::Text(text)]);
        editor.cursor = Point::new(84.0, 76.0);
        feed(&mut editor, "a");
        assert_eq!(editor.mode(), Mode::Text);
        assert!(editor.request_close(), "本文が変わっていない");
        feed(&mut editor, "x");
        assert!(!editor.request_close());
        feed(&mut editor, "<BS>");
        assert!(editor.request_close(), "元の本文に戻った");
    }

    #[test]
    fn 変形中は閉じる操作を止めモードを保つ() {
        let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(80.0, 80.0, 160.0, 160.0))]);
        editor.cursor = Point::new(80.0, 80.0);
        feed(&mut editor, "m");
        assert_eq!(editor.mode(), Mode::Transform);
        assert!(!editor.request_close());
        assert_eq!(editor.mode(), Mode::Transform);
        assert!(editor.request_close());
    }

    #[test]
    fn 点の編集中は閉じる操作を止めモードを保つ() {
        let mut path = BezPath::new();
        path.move_to((80.0, 80.0));
        path.line_to((160.0, 80.0));
        let mut editor = editor_with_shapes(vec![Shape::Path(path)]);
        editor.cursor = Point::new(80.0, 80.0);
        feed(&mut editor, "B");
        assert_eq!(editor.mode(), Mode::Points);
        assert!(editor.hints().is_some(), "ラベルが出ている");
        assert!(!editor.request_close());
        assert_eq!(editor.mode(), Mode::Points);
        assert!(editor.hints().is_some(), "ヒントは残る");
        assert!(editor.request_close());
    }

    #[test]
    fn コマンドラインに打ちかけの文字列は数えない() {
        let mut editor = Editor::default();
        feed(&mut editor, ":w foo.svg");
        assert_eq!(editor.mode(), Mode::Command);
        assert!(editor.request_close());
        assert_eq!(editor.mode(), Mode::Command);
    }

    #[test]
    fn ポップアップが開いていても閉じる操作の規則は同じ() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "il<Space>l<Space><Esc>:set fill=<CR>");
        assert!(editor.popup().is_some());
        assert!(!editor.request_close());
        assert!(editor.popup().is_some(), "ポップアップは残る");
        assert!(editor.request_close());
    }

    #[test]
    fn ヒントが開いていても閉じる操作の規則は同じ() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i2l<Space><Esc>");
        feed(&mut editor, "f");
        assert!(editor.hints().is_some());
        assert!(!editor.request_close());
        assert!(editor.hints().is_some(), "ヒントは残る");
        assert!(editor.request_close());
    }

    #[test]
    fn 変更がなければヒントが開いていても閉じる操作は通る() {
        let mut editor = editor_with_shapes(vec![Shape::rect(Rect::new(80.0, 80.0, 160.0, 160.0))]);
        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "f");
        assert!(editor.hints().is_some());
        assert!(editor.request_close());
        assert!(editor.hints().is_some());
    }
}

#[cfg(test)]
mod ex_repeat_tests {
    //! `:` 系の編集の `.` (§4.1)。対象は再生のたびに解決し直す。
    use super::basics::feed;
    use super::*;

    const GREEN: Color = Color::from_rgb8(0, 255, 0);

    /// 縦に並べた矩形 `count` 個。z順は上から。カーソルは先頭の代表点 (左上の角)。
    fn editor_with_rects(count: usize) -> Editor {
        let mut editor = Editor::default();
        let mut layer = editor.document.new_layer("layer0");
        for i in 0..count {
            let y = 96.0 + 80.0 * i as f64;
            let shape = Shape::rect(Rect::new(96.0, y, 160.0, y + 32.0));
            layer.push(editor.document.new_object(shape, Style::default()));
        }
        editor.document.replace_layers(vec![layer]);
        editor.cursor = Point::new(96.0, 96.0);
        editor
    }

    fn fill_at(editor: &Editor, z: usize) -> Option<Color> {
        editor.document.nth_leaf(z).unwrap().style.fill
    }

    #[test]
    fn ドットでfillを塗り回せる() {
        let mut editor = editor_with_rects(3);
        feed(&mut editor, ":fill #00ff00<CR>");
        assert_eq!(fill_at(&editor, 0), Some(GREEN));
        assert_eq!(fill_at(&editor, 1), None);

        feed(&mut editor, "w.w.");
        assert!(editor.message().is_none_or(|m| !m.is_error));
        for z in 0..3 {
            assert_eq!(fill_at(&editor, z), Some(GREEN), "{z} 番目");
        }
        // 1回の `.` は1つの undo 単位
        feed(&mut editor, "u");
        assert_eq!(fill_at(&editor, 2), None);
        assert_eq!(fill_at(&editor, 1), Some(GREEN));
    }

    #[test]
    fn ドットでstrokeを線幅ごと繰り返す() {
        let mut editor = editor_with_rects(2);
        feed(&mut editor, ":stroke #00ff00 5<CR>w.");
        let style = editor.document.nth_leaf(1).unwrap().style;
        assert_eq!(style.stroke, Some(GREEN));
        assert_eq!(style.stroke_width, 5.0);
    }

    #[test]
    fn ドットでscaleとrotateを繰り返す() {
        let mut editor = editor_with_rects(2);
        // 拡大した1つ目からはカーソルが外れるので、2つ目へは直接移る
        feed(&mut editor, ":scale 200<CR>");
        editor.cursor = Point::new(96.0, 176.0);
        feed(&mut editor, ".");
        let b = editor.document.nth_leaf(1).unwrap().bounding_box();
        assert!((b.width() - 128.0).abs() < 1e-6, "{b:?}");

        let mut editor = editor_with_rects(2);
        feed(&mut editor, ":rotate 30<CR>w.");
        let Shape::Rect(rect) = editor.document.nth_leaf(1).unwrap().shape else {
            panic!("矩形のまま回る");
        };
        assert!((rect.rotation - 30f64.to_radians()).abs() < 1e-9);
    }

    #[test]
    fn ビジュアルから実行したfillもドットではカーソル直下に効く() {
        let mut editor = editor_with_rects(3);
        // 上の2つを選んで塗る
        feed(&mut editor, "vw:fill #00ff00<CR>");
        assert_eq!(fill_at(&editor, 0), Some(GREEN));
        assert_eq!(fill_at(&editor, 1), Some(GREEN));
        // ノーマルで `.` を押すと、そのときのカーソル直下が対象になる
        feed(&mut editor, "w.");
        assert_eq!(fill_at(&editor, 2), Some(GREEN));
    }

    #[test]
    fn ドットで繰り返すfillは対象が無ければエラーで何も変えない() {
        let mut editor = editor_with_rects(1);
        feed(&mut editor, ":fill #00ff00<CR>");
        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, ".");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn 設定や保存はドットの対象にならない() {
        // ドキュメントの中身を変えないものは覚えない (vim がヤンクを覚えないのと同じ)。
        let mut editor = editor_with_rects(3);
        feed(&mut editor, ":fill #00ff00<CR>");
        let path = std::env::temp_dir().join(format!("vink-ex-repeat-{}.svg", std::process::id()));
        feed(&mut editor, ":set fill=#ff0000<CR>");
        feed(&mut editor, ":set gridwidth=8<CR>");
        feed(&mut editor, &format!(":w {}<CR>", path.display()));
        let _ = std::fs::remove_file(&path);
        feed(&mut editor, "w.");
        assert_eq!(
            fill_at(&editor, 1),
            Some(GREEN),
            "直前の編集は :fill のまま"
        );
    }

    #[test]
    fn 失敗したコマンドは直前の編集を置き換えない() {
        let mut editor = editor_with_rects(2);
        feed(&mut editor, ":fill #00ff00<CR>");
        feed(&mut editor, ":fill #zzz<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
        feed(&mut editor, "w.");
        assert_eq!(fill_at(&editor, 1), Some(GREEN));
    }

    #[test]
    fn resizeはドットの対象にならない() {
        let mut editor = editor_with_rects(2);
        feed(&mut editor, "dd:resize 400x300<CR>");
        // 残った1つ (元の2番目) へ移って `.` を押すと `dd` が繰り返される
        feed(&mut editor, "w.");
        assert_eq!(editor.document.leaf_count(), 0);
    }
}

#[cfg(test)]
mod restack_tests {
    //! 重なり順のオペレータ `>` `<` (§4.1)。
    use super::basics::feed;
    use super::*;
    use crate::document::Group;

    /// 縦に並べた矩形の入ったレイヤー。
    fn layer_of(editor: &mut Editor, name: &str, ys: &[f64]) -> Group {
        let mut layer = editor.document.new_layer(name);
        for &y in ys {
            let shape = Shape::rect(Rect::new(96.0, y, 160.0, y + 32.0));
            layer.push(editor.document.new_object(shape, Style::default()));
        }
        layer
    }

    /// 縦に並べた矩形 `count` 個。i 番目の代表点は (96, 96 + 80i)。
    fn editor_with_rects(count: usize) -> Editor {
        let mut editor = Editor::default();
        let ys: Vec<f64> = (0..count).map(|i| 96.0 + 80.0 * i as f64).collect();
        let layer = layer_of(&mut editor, "layer0", &ys);
        editor.document.replace_layers(vec![layer]);
        editor
    }

    /// i 番目に作った矩形の代表点へカーソルを置く。
    fn on(editor: &mut Editor, i: usize) {
        editor.cursor = Point::new(96.0, 96.0 + 80.0 * i as f64);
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
        assert!(editor.message().is_some_and(|m| m.is_error));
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
}

#[cfg(test)]
mod flip_tests {
    //! 反転 (負の倍率) で矩形と楕円に余計な回転が付かないこと (§9 の「鏡映では降格しない」)。
    use super::basics::feed;
    use super::*;
    use crate::document::RotatedRect;

    const RECT: Rect = Rect::new(80.0, 80.0, 160.0, 120.0);

    fn editor_with(shape: Shape) -> Editor {
        let mut editor = Editor::default();
        let mut layer = editor.document.new_layer("layer0");
        layer.push(editor.document.new_object(shape, Style::default()));
        editor.document.replace_layers(vec![layer]);
        editor.cursor = editor.document.nth_leaf(0).unwrap().anchor();
        editor
    }

    fn rect_of(editor: &Editor) -> RotatedRect {
        match editor.document.nth_leaf(0).unwrap().shape {
            Shape::Rect(rect) => rect,
            ref other => panic!("矩形のまま残らない: {other:?}"),
        }
    }

    fn near(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    #[test]
    fn 左右に反転した軸平行な矩形は回転を持たない() {
        let mut editor = editor_with(Shape::rect(RECT));
        feed(&mut editor, "S199h<Esc>");
        let flipped = rect_of(&editor);
        assert!(flipped.rotation.abs() < 1e-12, "{flipped:?}");
        assert!((flipped.rect.width() - 80.0).abs() < 1e-6, "{flipped:?}");
        // 代表点は見た目の左上の角。反対の角 (右下) へ移らない。
        let anchor = editor.document.nth_leaf(0).unwrap().anchor();
        assert!(near(anchor, Point::new(80.0, 80.0)), "{anchor:?}");
        // `w` もそこへ着く
        feed(&mut editor, "gg0w");
        assert!(near(editor.cursor(), Point::new(80.0, 80.0)));

        let svg = crate::svg::to_svg(&editor.document);
        assert!(!svg.contains("transform"), "{svg}");
    }

    #[test]
    fn 上下や両軸の反転でも回転を持たない() {
        for keys in ["S199k<Esc>", ":scale -100<CR>"] {
            let mut editor = editor_with(Shape::rect(RECT));
            feed(&mut editor, keys);
            let flipped = rect_of(&editor);
            assert!(flipped.rotation.abs() < 1e-12, "{keys}: {flipped:?}");
            assert!(
                near(flipped.rect.origin(), RECT.origin()),
                "{keys}: {flipped:?}"
            );
        }
    }

    #[test]
    fn 回した矩形の反転は逆向きの回転になる() {
        let rect = RotatedRect::new(RECT, 0.5);
        let mut editor = editor_with(Shape::Rect(rect));
        feed(&mut editor, "S199h<Esc>");
        let flipped = rect_of(&editor);
        assert!((flipped.rotation + 0.5).abs() < 1e-9, "{flipped:?}");
        // 代表点は「逆向きに回した同じ矩形」の左上の角
        let expected = RotatedRect::new(RECT, -0.5);
        let anchor = editor.document.nth_leaf(0).unwrap().anchor();
        assert!(
            (anchor - expected.affine() * RECT.origin()).hypot() < 1e-3,
            "{anchor:?}"
        );
    }

    #[test]
    fn 反転した矩形はundoで元に戻りsvgの往復で回転を持たない() {
        let mut editor = editor_with(Shape::rect(RECT));
        feed(&mut editor, "S199h<Esc>");
        let flipped = rect_of(&editor);

        let reread = crate::svg::from_svg(&crate::svg::to_svg(&editor.document)).unwrap();
        let Shape::Rect(back) = reread.nth_leaf(0).unwrap().shape else {
            panic!("矩形のまま往復しない");
        };
        assert_eq!(back.rotation, 0.0);
        assert!(near(back.rect.origin(), flipped.rect.origin()));
        assert!((back.rect.width() - flipped.rect.width()).abs() < 1e-6);

        feed(&mut editor, "u");
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().shape,
            Shape::rect(RECT)
        );
    }

    #[test]
    fn 反転した軸平行な楕円も回転を持たず代表点は右端のまま() {
        let ellipse = Ellipse::new(Point::new(200.0, 200.0), Vec2::new(48.0, 24.0), 0.0);
        let mut editor = editor_with(Shape::Ellipse(ellipse));
        feed(&mut editor, "S199h<Esc>");
        let Shape::Ellipse(flipped) = editor.document.nth_leaf(0).unwrap().shape else {
            panic!("楕円のまま残らない");
        };
        let (radii, rotation) = flipped.radii_and_rotation();
        assert!(rotation.abs() < 1e-12, "{rotation}");
        assert!((radii.x - 48.0).abs() < 1e-6);
        let anchor = editor.document.nth_leaf(0).unwrap().anchor();
        assert!(near(anchor, Point::new(248.0, 200.0)), "{anchor:?}");
        let svg = crate::svg::to_svg(&editor.document);
        assert!(!svg.contains("transform"), "{svg}");
    }
}

#[cfg(test)]
mod visual_repeat_tests {
    //! ビジュアルの `.` (§4.3)。直前の編集を選択集合に対して繰り返す。
    use super::basics::feed;
    use super::*;

    const GREEN: Color = Color::from_rgb8(0, 255, 0);

    /// 縦に並べた矩形 `count` 個 (作った順に [`id`] の 0, 1, …)。i 番目の代表点は (96, 96 + 80i)。
    fn editor_with_rects(count: usize) -> Editor {
        let mut editor = Editor::default();
        let objects: Vec<Object> = (0..count)
            .map(|i| {
                let y = 96.0 + 80.0 * i as f64;
                let shape = Shape::rect(Rect::new(96.0, y, 160.0, y + 32.0));
                editor.document.new_object(shape, Style::default())
            })
            .collect();
        assert_eq!(objects[0].id, id(0));
        let mut layer = editor.document.new_layer("layer0");
        for object in objects {
            layer.push(object);
        }
        editor.document.replace_layers(vec![layer]);
        editor
    }

    /// i 番目に作った矩形の ID。既定のドキュメントのレイヤーが ID 0 を取っているので 1 から。
    fn id(i: u64) -> ObjectId {
        ObjectId(i + 1)
    }

    fn on(editor: &mut Editor, i: usize) {
        editor.cursor = Point::new(96.0, 96.0 + 80.0 * i as f64);
    }

    /// z順に並べた、作った順の番号。
    fn ids(editor: &Editor) -> Vec<u64> {
        editor
            .document
            .objects()
            .map(|o| o.id.0 - id(0).0)
            .collect()
    }

    fn fill_of(editor: &Editor, i: u64) -> Option<Color> {
        editor.document.object_by_id(id(i)).unwrap().style.fill
    }

    #[test]
    fn 選択集合にfillを繰り返して選択を消費する() {
        let mut editor = editor_with_rects(4);
        on(&mut editor, 0);
        feed(&mut editor, ":fill #00ff00<CR>");
        on(&mut editor, 1);
        feed(&mut editor, "vw.");
        assert_eq!(editor.mode(), Mode::Normal, "成功したらノーマルへ戻る");
        assert!(editor.selection().is_empty());
        assert_eq!(fill_of(&editor, 1), Some(GREEN));
        assert_eq!(fill_of(&editor, 2), Some(GREEN));
        assert_eq!(fill_of(&editor, 3), None);
        // 消費した選択は gv で戻せる
        feed(&mut editor, "gv");
        assert_eq!(editor.selection(), &[id(1), id(2)]);
    }

    #[test]
    fn モーションを取った削除も選択集合に対して繰り返す() {
        // `dw` は 0 と 1 を消す。ビジュアルの `.` は線分ではなく選択集合 (3 だけ) を消す。
        let mut editor = editor_with_rects(5);
        on(&mut editor, 0);
        feed(&mut editor, "dw");
        assert_eq!(ids(&editor), vec![2, 3, 4]);
        on(&mut editor, 3);
        feed(&mut editor, "v.");
        assert_eq!(ids(&editor), vec![2, 4]);
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn xも選択集合を消す() {
        let mut editor = editor_with_rects(4);
        on(&mut editor, 0);
        feed(&mut editor, "x");
        on(&mut editor, 1);
        feed(&mut editor, "vw.");
        assert_eq!(ids(&editor), vec![3]);
        // 1回の `.` は1つの undo 単位
        feed(&mut editor, "u");
        assert_eq!(ids(&editor), vec![1, 2, 3]);
    }

    #[test]
    fn 段数ごと重なり順の変更を繰り返す() {
        let mut editor = editor_with_rects(5);
        on(&mut editor, 4);
        feed(&mut editor, "2<lt><lt>");
        assert_eq!(ids(&editor), vec![0, 1, 4, 2, 3]);
        // 2 と 3 (z順で末尾の2つ) を選んで2段後ろへ
        on(&mut editor, 2);
        feed(&mut editor, "v10j.");
        assert_eq!(ids(&editor), vec![0, 2, 3, 1, 4]);
    }

    #[test]
    fn 変形を選択集合に繰り返す() {
        let mut editor = editor_with_rects(3);
        on(&mut editor, 0);
        feed(&mut editor, "m2l<Esc>");
        on(&mut editor, 1);
        feed(&mut editor, "vw.");
        let xs: Vec<f64> = editor
            .document
            .objects()
            .map(|o| o.bounding_box().x0)
            .collect();
        assert_eq!(xs, vec![112.0, 112.0, 112.0]);
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn 選択が空ならエラーでビジュアルのまま残る() {
        let mut editor = editor_with_rects(2);
        on(&mut editor, 0);
        feed(&mut editor, ":fill #00ff00<CR>");
        // 何も囲まない矩形選択
        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "<C-v>l.");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(fill_of(&editor, 1), None, "カーソル直下にも落ちない");
    }

    #[test]
    fn 繰り返す編集がなければエラーでビジュアルのまま残る() {
        let mut editor = editor_with_rects(2);
        on(&mut editor, 0);
        feed(&mut editor, "v.");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection(), &[id(0)]);
    }

    #[test]
    fn ペーストはカーソル位置へ貼って選択を終える() {
        // ペーストは対象を取らないので、選択に関係なくカーソル位置へ貼る。
        let mut editor = editor_with_rects(2);
        on(&mut editor, 0);
        feed(&mut editor, "yy");
        editor.cursor = Point::new(400.0, 96.0);
        feed(&mut editor, "P");
        on(&mut editor, 1);
        feed(&mut editor, "v.");
        assert_eq!(editor.document.leaf_count(), 4);
        assert_eq!(editor.mode(), Mode::Normal);
        let last = editor.document.nth_leaf(3).unwrap().anchor();
        assert_eq!(last, Point::new(96.0, 176.0));
    }
}

#[cfg(test)]
mod display_option_tests {
    use super::basics::feed;
    use super::*;

    #[test]
    fn gridwidthは幅だけを変え表示は変えない() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set gridwidth=16<CR>");
        assert_eq!(editor.grid, 16.0);
        assert!(editor.show_grid, "幅を変えても線は出たまま");
    }

    #[test]
    fn 真偽の設定は3つの形を受ける() {
        // `opt` / `noopt` / `opt!` は vim と同じ形。
        for (option, read) in [
            ("grid", (|e: &Editor| e.show_grid) as fn(&Editor) -> bool),
            ("ruler", |e: &Editor| e.relative_ruler),
        ] {
            let mut editor = Editor::default();
            feed(&mut editor, &format!(":set {option}<CR>"));
            assert!(read(&editor), "{option} を on にできない");
            feed(&mut editor, &format!(":set no{option}<CR>"));
            assert!(!read(&editor), "no{option} で off にできない");
            feed(&mut editor, &format!(":set {option}!<CR>"));
            assert!(read(&editor), "{option}! で戻せない");
            feed(&mut editor, &format!(":set {option}!<CR>"));
            assert!(!read(&editor), "{option}! でもう一度切り替わらない");
        }
    }

    #[test]
    fn zrとzgで表示を切り替える() {
        let mut editor = Editor::default();
        assert!(editor.show_grid && !editor.relative_ruler, "既定の状態");

        feed(&mut editor, "zr");
        assert!(editor.relative_ruler, "zr で相対目盛りが出る");
        feed(&mut editor, "zr");
        assert!(!editor.relative_ruler, "zr でもう一度消える");

        feed(&mut editor, "zg");
        assert!(!editor.show_grid, "zg でグリッド線が消える");
        feed(&mut editor, "zg");
        assert!(editor.show_grid, "zg でもう一度出る");
    }

    #[test]
    fn 知らない設定はエラーにする() {
        for line in [":set nosuch<CR>", ":set nosuch!<CR>", ":set nosuch=1<CR>"] {
            let mut editor = Editor::default();
            feed(&mut editor, line);
            assert!(
                editor.message().is_some_and(|m| m.is_error),
                "{line} がエラーにならない"
            );
        }
    }
}

#[cfg(test)]
mod command_line_tests {
    use super::basics::feed;
    use super::*;

    #[test]
    fn 実行した行を遡れる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set ruler<CR>");
        feed(&mut editor, ":set noruler<CR>");
        feed(&mut editor, ":<Up>");
        assert_eq!(editor.command_line(), "set noruler");
        feed(&mut editor, "<Up>");
        assert_eq!(editor.command_line(), "set ruler");
        feed(&mut editor, "<Down>");
        assert_eq!(editor.command_line(), "set noruler");
    }

    #[test]
    fn ctrlpとctrlnでも遡れる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set ruler<CR>");
        feed(&mut editor, ":<C-p>");
        assert_eq!(editor.command_line(), "set ruler");
        feed(&mut editor, "<C-n>");
        assert_eq!(editor.command_line(), "", "打ちかけの行へ戻る");
    }

    #[test]
    fn 遡った行をそのまま実行できる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set ruler<CR>");
        assert!(editor.relative_ruler);
        feed(&mut editor, ":set noruler<CR>");
        assert!(!editor.relative_ruler);
        feed(&mut editor, ":<Up><Up><CR>");
        assert!(editor.relative_ruler, "遡った `:set ruler` が効く");
    }

    #[test]
    fn tabでコマンド名を補完する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":res<Tab>");
        assert_eq!(
            editor.command_line(),
            "resize",
            "1つしかなければそのまま入る"
        );
    }

    #[test]
    fn setの設定名も補完する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set gridw<Tab>");
        assert_eq!(editor.command_line(), "set gridwidth=");
    }

    #[test]
    fn ペンの設定名も補完する() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set strokew<Tab>");
        assert_eq!(editor.command_line(), "set strokewidth=");
    }

    #[test]
    fn 補完候補が複数なら並べて出す() {
        let mut editor = Editor::default();
        feed(&mut editor, ":e<Tab>");
        let (candidates, at) = editor.command_candidates().expect("複数あるはず");
        assert!(candidates.len() > 1);
        assert_eq!(at, None, "1回目は一覧だけ");
        let len = candidates.len();

        feed(&mut editor, "<Tab>");
        let (candidates, at) = editor.command_candidates().unwrap();
        assert_eq!(candidates[at.expect("当たっている")], editor.command_line());
        // 逆送りもできる。先頭から戻ると末尾へ回る
        feed(&mut editor, "<S-Tab>");
        let (_, back) = editor.command_candidates().unwrap();
        assert_eq!(back, Some(len - 1));
    }

    #[test]
    fn 補完してから実行できる() {
        let mut editor = Editor::default();
        feed(&mut editor, ":res<Tab> 400x300<CR>");
        assert_eq!(editor.document.canvas, Size::new(400.0, 300.0));
    }
}

#[cfg(test)]
mod jump_landing_tests {
    use super::basics::{editor_at, feed};
    use super::*;

    /// 変形で代表点を格子から外した図形を1つ置く。
    fn editor_with_offgrid_object() -> Editor {
        let mut editor = Editor::default();
        let mut path = BezPath::new();
        path.move_to(Point::new(96.0, 96.0));
        path.line_to(Point::new(160.0, 96.0));
        let object = editor
            .document
            .new_object(Shape::Path(path), Style::default());
        let mut layer = editor.document.new_layer("layer0");
        layer.push(object);
        editor.document.replace_layers(vec![layer]);
        // 中心まわりに回すと、始点が交点から外れる。
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "R30l<Esc>");
        editor.cursor = Point::new(8.0, 8.0);
        editor
    }

    #[test]
    fn wは代表点そのものに着地する() {
        let mut editor = editor_with_offgrid_object();
        let anchor = editor.document.nth_leaf(0).unwrap().anchor();
        assert!(
            (anchor.x % DEFAULT_GRID).abs() > 1e-6,
            "前提: 代表点が格子から外れている ({anchor:?})"
        );
        feed(&mut editor, "w");
        assert!(
            (editor.cursor() - anchor).hypot() < 1e-9,
            "着地 {:?} が代表点 {anchor:?} と一致しない",
            editor.cursor()
        );
    }

    #[test]
    fn 着地した先で編集が空振りしない() {
        let mut editor = editor_with_offgrid_object();
        feed(&mut editor, "wx");
        assert_eq!(editor.document.leaf_count(), 0, "x が効く");
    }

    #[test]
    fn 次のhjklで格子へ戻る() {
        let mut editor = editor_with_offgrid_object();
        feed(&mut editor, "wl");
        let c = editor.cursor();
        assert!(
            (c.x % DEFAULT_GRID).abs() < 1e-9 && (c.y % DEFAULT_GRID).abs() < 1e-9,
            "hjkl のあとは交点に載る ({c:?})"
        );
    }

    #[test]
    fn 位置モーションは格子の交点に載る() {
        let mut editor = editor_at(8.0, 8.0);
        for keys in [
            "3l", "2j", "gg", "G", "0", "$", "H", "M", "L", "g0", "gm", "g$",
        ] {
            feed(&mut editor, keys);
            let c = editor.cursor();
            assert!(
                (c.x % DEFAULT_GRID).abs() < 1e-9 && (c.y % DEFAULT_GRID).abs() < 1e-9,
                "{keys} のあとが交点でない ({c:?})"
            );
        }
    }
}

/// ビュー (§4.1 の `zz` `zi` `zo`、`H` `M` `L`)。
#[cfg(test)]
mod view_tests {
    use super::basics::feed;
    use super::*;
    use crate::document::DEFAULT_CANVAS;

    /// キャンバス全体がちょうど見えている状態から始める。
    fn editor_with_view() -> Editor {
        let mut editor = Editor::default();
        editor.set_view_area(DEFAULT_CANVAS, 1.0);
        editor
    }

    /// その点が見えているか。可視範囲は閉区間として見る (端はまだ見えている)。
    fn shows(editor: &Editor, p: Point) -> bool {
        let visible = editor.view.visible();
        (visible.x0..=visible.x1).contains(&p.x) && (visible.y0..=visible.y1).contains(&p.y)
    }

    #[test]
    fn 等倍ではhmlがキャンバスの上端中央下端へ行く() {
        let mut editor = editor_with_view();
        feed(&mut editor, "H");
        assert_eq!(editor.cursor().y, 0.0);
        feed(&mut editor, "L");
        assert_eq!(editor.cursor().y, DEFAULT_CANVAS.height);
        // 中央は交点に載るまで丸められる。
        feed(&mut editor, "M");
        assert!((editor.cursor().y - DEFAULT_CANVAS.height / 2.0).abs() <= DEFAULT_GRID / 2.0);
    }

    #[test]
    fn hmlはx座標を保つ() {
        let mut editor = editor_with_view();
        feed(&mut editor, "0 8l");
        let x = editor.cursor().x;
        for keys in ["H", "M", "L"] {
            feed(&mut editor, keys);
            assert_eq!(editor.cursor().x, x, "{keys} が x を動かした");
        }
    }

    #[test]
    fn 拡大するとhとlは見えている範囲の端へ行く() {
        let mut editor = editor_with_view();
        feed(&mut editor, "zz8zi");
        let visible = editor.view.visible();
        assert!(
            visible.height() < DEFAULT_CANVAS.height,
            "拡大できていない ({visible:?})"
        );
        feed(&mut editor, "H");
        let top = editor.cursor().y;
        assert!(top > 0.0, "キャンバスの上端まで行ってしまった");
        assert!(
            (top - visible.y0).abs() <= DEFAULT_GRID,
            "見えている上端から離れている ({top} vs {visible:?})"
        );
    }

    #[test]
    fn ziとzoは倍率を1段ずつ変えカウントで段数を取る() {
        let mut editor = editor_with_view();
        feed(&mut editor, "zi");
        assert!((editor.view.zoom() - 1.25).abs() < 1e-9);
        feed(&mut editor, "zo");
        assert!((editor.view.zoom() - 1.0).abs() < 1e-9);
        feed(&mut editor, "3zi");
        assert!((editor.view.zoom() - 1.25_f64.powi(3)).abs() < 1e-9);
    }

    #[test]
    fn zzはカーソルを表示の中央へ持ってくる() {
        let mut editor = editor_with_view();
        feed(&mut editor, "8zi");
        feed(&mut editor, "0gg20l20j");
        feed(&mut editor, "zz");
        let center = editor.view.visible().center();
        let cursor = editor.cursor();
        assert!(
            (center - cursor).hypot() < 1e-6,
            "中央に来ていない ({center:?} vs {cursor:?})"
        );
    }

    #[test]
    fn 拡大中に動くと表示がカーソルを追う() {
        let mut editor = editor_with_view();
        feed(&mut editor, "0gg8zi");
        // 右へ抜けていく。ビューが追わなければ画面外に出る。
        for _ in 0..40 {
            feed(&mut editor, "5l");
            assert!(
                shows(&editor, editor.cursor()),
                "カーソルが画面外に出た ({:?} vs {:?})",
                editor.cursor(),
                editor.view.visible()
            );
        }
    }

    #[test]
    fn 等倍ではg0とgダラーがキャンバスの左端右端へ行く() {
        let mut editor = editor_with_view();
        feed(&mut editor, "g0");
        assert_eq!(editor.cursor().x, 0.0);
        feed(&mut editor, "g$");
        assert_eq!(editor.cursor().x, DEFAULT_CANVAS.width);
        // 中央は交点に載るまで丸められる。
        feed(&mut editor, "gm");
        assert!((editor.cursor().x - DEFAULT_CANVAS.width / 2.0).abs() <= DEFAULT_GRID / 2.0);
    }

    #[test]
    fn g0とgダラーはy座標を保つ() {
        let mut editor = editor_with_view();
        feed(&mut editor, "gg8j");
        let y = editor.cursor().y;
        for keys in ["g0", "gm", "g$"] {
            feed(&mut editor, keys);
            assert_eq!(editor.cursor().y, y, "{keys} が y を動かした");
        }
    }

    #[test]
    fn 拡大するとg0とgmは見えている範囲で決まる() {
        let mut editor = editor_with_view();
        feed(&mut editor, "zz8zi");
        let visible = editor.view.visible();
        assert!(visible.width() < DEFAULT_CANVAS.width, "拡大できていない");
        feed(&mut editor, "g0");
        let left = editor.cursor().x;
        assert!(left > 0.0, "キャンバスの左端まで行ってしまった");
        assert!(
            (left - visible.x0).abs() <= DEFAULT_GRID,
            "見えている左端から離れている ({left} vs {visible:?})"
        );
        feed(&mut editor, "gm");
        let middle = editor.cursor().x;
        assert!(
            (middle - visible.center().x).abs() <= DEFAULT_GRID,
            "見えている中央から離れている ({middle} vs {visible:?})"
        );
    }

    #[test]
    fn 縮小しきってもキャンバス全体が見えたままになる() {
        let mut editor = editor_with_view();
        feed(&mut editor, "20zo");
        let visible = editor.view.visible();
        assert!(
            visible.contains(Point::ZERO)
                && visible.contains(Point::new(DEFAULT_CANVAS.width, DEFAULT_CANVAS.height)),
            "キャンバスが収まっていない ({visible:?})"
        );
        // 縮小しても中央はキャンバスの中央のまま。外の余白へは寄らない。
        assert_eq!(
            visible.center(),
            Point::new(DEFAULT_CANVAS.width / 2.0, DEFAULT_CANVAS.height / 2.0)
        );
    }

    /// (96, 96) から右へ2グリッドの線を1本描き、カーソルを始点へ置く。
    fn line_at_96(editor: &mut Editor) {
        editor.cursor = Point::new(96.0, 96.0);
        feed(editor, "i2l<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);
    }

    /// 拡大して、カーソルが画面の外に出るまでパンした状態。
    fn panned_away() -> Editor {
        let mut editor = editor_with_view();
        line_at_96(&mut editor);
        feed(&mut editor, "8zi");
        assert!(editor.pan_by(Vec2::new(-1200.0, -1200.0)));
        assert!(!shows(&editor, editor.cursor()), "カーソルがまだ見えている");
        editor
    }

    #[test]
    fn パンはカーソルも選択も未保存の状態も変えない() {
        let mut editor = editor_with_view();
        line_at_96(&mut editor);
        feed(&mut editor, "v");
        assert_eq!(editor.selection().len(), 1);
        feed(&mut editor, "4zi");

        let cursor = editor.cursor();
        let selection = editor.selection().to_vec();
        let modified = editor.is_modified();
        let leaves = editor.document.leaf_count();
        assert!(modified, "描いたので未保存");

        assert!(editor.pan_by(Vec2::new(24.0, 16.0)));
        assert_eq!(editor.cursor(), cursor);
        assert_eq!(editor.selection(), selection.as_slice());
        assert_eq!(editor.is_modified(), modified);
        assert_eq!(editor.document.leaf_count(), leaves);

        let before = editor.view;
        assert!(editor.zoom_at(1, Point::new(200.0, 150.0)));
        assert_ne!(editor.view, before);
        assert_eq!(editor.cursor(), cursor);
        assert_eq!(editor.selection(), selection.as_slice());
        assert_eq!(editor.is_modified(), modified);
    }

    #[test]
    fn 拡大してパンしたあとfを押しても画面は戻らずラベルを選ぶと戻る() {
        let mut editor = editor_with_view();
        line_at_96(&mut editor);
        // 2本目はカーソルから離れた所へ置く。パンした画面の端の近くに来る。
        editor.cursor = Point::new(408.0, 376.0);
        feed(&mut editor, "i2l<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "8zi");
        assert!(editor.pan_by(Vec2::new(-1200.0, -1200.0)));
        assert!(!shows(&editor, editor.cursor()));

        let before = editor.view;
        feed(&mut editor, "f");
        assert!(editor.hints().is_some());
        assert_eq!(editor.view, before, "ヒント待ちのあいだは戻さない");
        assert_eq!(editor.cursor(), Point::new(96.0, 96.0));

        let second = editor.hints().unwrap().hints[1].label.clone();
        feed(&mut editor, &second);
        assert!(editor.hints().is_none());
        assert_eq!(editor.cursor(), Point::new(408.0, 376.0));
        assert_ne!(editor.view, before);
        assert!(shows(&editor, editor.cursor()), "ラベルを選んだら見える");
    }

    #[test]
    fn キー列の途中では画面を戻さず操作が終わると戻る() {
        let mut editor = panned_away();
        let before = editor.view;
        feed(&mut editor, "3");
        assert_eq!(editor.view, before, "キー列の途中では戻さない");
        assert!(!shows(&editor, editor.cursor()));

        feed(&mut editor, "l");
        assert_ne!(editor.view, before);
        assert!(shows(&editor, editor.cursor()));
    }

    #[test]
    fn レジスタ名待ちでも画面を戻さず取り終えると戻る() {
        let mut editor = panned_away();
        let before = editor.view;
        feed(&mut editor, "q");
        assert_eq!(editor.view, before, "レジスタ名を待つあいだは戻さない");
        feed(&mut editor, "a");
        assert!(shows(&editor, editor.cursor()));
    }

    #[test]
    fn 注目点ヒントはラベルを出す前にカーソルへ戻す() {
        let mut editor = editor_with_view();
        line_at_96(&mut editor);
        feed(&mut editor, "8zi");
        assert!(editor.pan_by(Vec2::new(-1200.0, -1200.0)));
        assert!(!shows(&editor, editor.cursor()));

        let before = editor.view;
        feed(&mut editor, "F");
        assert!(editor.hints().is_some());
        assert_ne!(editor.view, before, "F は出す前に戻す");
        assert!(shows(&editor, editor.cursor()));
    }

    #[test]
    fn 点の編集のラベルも出す前にカーソルへ戻す() {
        let mut editor = editor_with_view();
        line_at_96(&mut editor);
        feed(&mut editor, "8zi");
        assert!(editor.pan_by(Vec2::new(-1200.0, -1200.0)));
        assert!(!shows(&editor, editor.cursor()));

        let before = editor.view;
        feed(&mut editor, "B");
        assert_eq!(editor.mode(), Mode::Points);
        assert!(editor.hints().is_some());
        assert_ne!(editor.view, before, "B は出す前に戻す");
        assert!(shows(&editor, editor.cursor()));
    }

    #[test]
    fn ポップアップ中はマウスで動かさない() {
        let mut editor = editor_with_view();
        line_at_96(&mut editor);
        feed(&mut editor, "4zi");
        feed(&mut editor, ":fill<CR>");
        assert!(editor.popup().is_some());

        let before = editor.view;
        assert!(!editor.pan_by(Vec2::new(24.0, 16.0)));
        assert!(!editor.zoom_at(1, Point::new(200.0, 150.0)));
        assert_eq!(editor.view, before);
    }

    #[test]
    fn マウスのズームは画面上の点を固定する() {
        let mut editor = editor_with_view();
        feed(&mut editor, "4zi");
        let screen = Point::new(240.0, 180.0);
        let focus = editor.view.to_canvas(screen);
        let before = editor.view.to_screen(focus);

        assert!(editor.zoom_at(1, screen));
        assert!((editor.view.zoom() - 1.25_f64.powi(5)).abs() < 1e-9);
        let after = editor.view.to_screen(focus);
        assert!((after - before).hypot() <= 1.0, "{before:?} -> {after:?}");
    }

    #[test]
    fn キャンバスの外を指すズームはキャンバスの中へ収める() {
        let mut editor = editor_with_view();
        feed(&mut editor, "4zi");
        for screen in [Point::new(-600.0, -600.0), Point::new(2000.0, 2000.0)] {
            let focus = editor.view.to_canvas(screen);
            let inside = Point::new(
                focus.x.clamp(0.0, DEFAULT_CANVAS.width),
                focus.y.clamp(0.0, DEFAULT_CANVAS.height),
            );
            let before = editor.view.to_screen(inside);
            assert!(editor.zoom_at(1, screen));
            let after = editor.view.to_screen(inside);
            assert!(
                (after - before).hypot() <= 1.0,
                "{screen:?}: {before:?} -> {after:?}"
            );
        }
    }

    #[test]
    fn マウスの操作はマクロの録画に入らない() {
        let mut editor = editor_with_view();
        line_at_96(&mut editor);
        feed(&mut editor, "4zi");
        feed(&mut editor, "qa");
        assert!(editor.recording_register().is_some());

        editor.pan_by(Vec2::new(24.0, 16.0));
        editor.zoom_at(1, Point::new(200.0, 150.0));
        feed(&mut editor, "q");
        assert!(editor.macros.registers[&'a'].is_empty());
    }
}

/// ジャンプリスト (§4.1 の `<C-o>` / `<C-i>`)。
#[cfg(test)]
mod jump_list_tests {
    use super::basics::feed;
    use super::*;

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
        assert!(editor.message().is_some_and(|m| m.is_error));
        feed(&mut editor, "G");
        feed(&mut editor, "<C-i>");
        assert!(
            editor.message().is_some_and(|m| m.is_error),
            "先頭で <C-i> は空振りする"
        );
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
}

mod action_tests {
    //! `Editor::run(Action)` と `:` コマンドの登録表 (§5)。
    use super::basics::{editor_at, feed};
    use super::*;
    use crate::input::keymap::{Bind, Keymap};

    fn editor_with_rect() -> Editor {
        let mut editor = Editor::default();
        feed(&mut editor, ":set gridwidth=8<CR>");
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "iR8l8j<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);
        editor
    }

    #[test]
    fn runはエラーを戻り値で返し表示しない() {
        let mut editor = editor_at(400.0, 400.0);
        let result = editor.run(Action::Simple {
            action: SimpleAction::DeleteUnderCursor,
            count: 1,
        });
        assert!(result.is_err());
        assert!(editor.message().is_none(), "表示は呼び出し側の役目");

        // 打鍵から呼べば feed_key がステータスラインに出す
        feed(&mut editor, "x");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn runで知らせも返る() {
        let mut editor = editor_with_rect();
        let result = editor.run(Action::Operate {
            operator: Operator::Yank,
            target: Target::Implicit,
            count: 1,
        });
        assert_eq!(result, Ok(Some("yanked 1 object(s)".to_owned())));
    }

    #[test]
    fn コマンドもrunから実行できる() {
        let mut editor = editor_with_rect();
        editor.run(Action::Ex("fill #ff0000".into())).unwrap();
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().style.fill,
            Some(Color::from_rgb8(255, 0, 0))
        );
        let error = editor.run(Action::Ex("nosuch".into())).unwrap_err();
        assert_eq!(error.to_string(), "unknown command: nosuch");
    }

    #[test]
    fn キーに引数付きの操作を割り当てられる() {
        // M10 で設定ファイルから `:fill #f00` のような操作をキーに割り当てる入口。
        let mut keymap = Keymap::default();
        keymap
            .bind(
                Mode::Normal,
                "<C-f>",
                Bind::Action(Action::Ex("fill #ff0000".into())),
            )
            .unwrap();
        let mut editor = editor_with_rect();
        editor.parser = Parser::with_keymap(keymap);

        feed(&mut editor, "<C-f>");
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().style.fill,
            Some(Color::from_rgb8(255, 0, 0))
        );
        // 1回の操作なので u 一回で戻る
        feed(&mut editor, "u");
        assert_eq!(editor.document.nth_leaf(0).unwrap().style.fill, None);
    }

    #[test]
    fn 登録したコマンドはどれも未知のコマンドにならない() {
        for command in ex::EX_COMMANDS {
            let mut editor = Editor::default();
            let result = editor.run(Action::Ex(command.name.to_owned()));
            if let Err(error) = result {
                assert!(
                    !error.to_string().starts_with("unknown command"),
                    ":{} が登録表にあるのに実行できない",
                    command.name
                );
            }
        }
    }

    #[test]
    fn 補完に出るのは登録表のコマンドだけ() {
        // 以前は補完の表と実行の match が別にあり、source や background が
        // 補完で出てくるのに実行すると unknown command になった。今はどちらも登録表を引く
        // (source は M10、background は M12 で実装した)。
        for (stem, name) in [("back", "background"), ("noback", "nobackground")] {
            let mut editor = Editor::default();
            feed(&mut editor, &format!(":{stem}<Tab>"));
            assert!(
                editor.command_line().starts_with(name),
                "{stem} → {}",
                editor.command_line()
            );
        }
        let vocabulary = vocabulary();
        let names: Vec<&str> = vocabulary
            .commands
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        let registered: Vec<&str> = ex::EX_COMMANDS.iter().map(|c| c.name).collect();
        for name in &names {
            assert!(registered.contains(name), "{name}");
        }
        assert_eq!(names.len(), registered.len());
    }

    #[test]
    fn zrとsetは同じ設定を切り替える() {
        let mut editor = Editor::default();
        feed(&mut editor, "zr");
        assert!(editor.relative_ruler);
        feed(&mut editor, ":set ruler!<CR>");
        assert!(!editor.relative_ruler);
        feed(&mut editor, ":set grid!<CR>");
        assert!(!editor.show_grid);
        feed(&mut editor, "zg");
        assert!(editor.show_grid);
    }

    #[test]
    fn ドットで数値指定の変形を繰り返す() {
        let mut editor = editor_with_rect();
        feed(&mut editor, ":move 16 0<CR>");
        assert_eq!(editor.document.nth_leaf(0).unwrap().anchor().x, 112.0);
        feed(&mut editor, ".");
        assert_eq!(editor.document.nth_leaf(0).unwrap().anchor().x, 128.0);
    }

    #[test]
    fn ドットで繰り返したmはカーソルも運ぶ() {
        let mut editor = editor_with_rect();
        feed(&mut editor, "m2l<Esc>");
        assert_eq!(editor.cursor(), Point::new(112.0, 96.0));
        feed(&mut editor, ".");
        assert_eq!(editor.cursor(), Point::new(128.0, 96.0));
        assert_eq!(editor.document.nth_leaf(0).unwrap().anchor().x, 128.0);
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
        assert!(editor.message().is_some_and(|m| m.is_error));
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
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.document.leaf_count(), 1);
    }

    #[test]
    fn マクロの再生もrunから呼べる() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "qai2l<Space><Esc>jq");
        assert_eq!(editor.document.leaf_count(), 1);
        editor
            .run(Action::PlayMacro {
                register: 'a',
                count: 2,
            })
            .unwrap();
        assert_eq!(editor.document.leaf_count(), 3);
        assert!(
            editor
                .run(Action::PlayMacro {
                    register: 'z',
                    count: 1
                })
                .is_err()
        );
    }
}

#[cfg(test)]
mod movement_everywhere_tests {
    //! 移動とビュー操作はノーマル・ビジュアル・ドローで共通 (§4.1)。割り当ての無い
    //! キーは知らせる (§5)。
    use super::basics::{editor_at, feed};
    use super::*;
    use crate::document::DEFAULT_CANVAS;
    use kurbo::PathEl;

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
}

#[cfg(test)]
mod absolute_motion_tests {
    //! 絶対位置へのモーション `{N}gg` `{N}G` `{N}|` (§4.1)。
    use super::basics::{editor_at, feed};
    use super::*;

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
}

#[cfg(test)]
mod point_hint_tests {
    //! `F` — カーソル直下のオブジェクトの注目点へのヒントジャンプ (§4.1)。
    use super::basics::{editor_at, feed};
    use super::*;
    use crate::hint::HintTarget;
    use kurbo::PathEl;

    /// (96, 96) から (160, 128) までの矩形を1つ置き、カーソルを左上の角に載せる。
    fn editor_with_rect() -> Editor {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "iR8l4j<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);
        editor
    }

    /// 出ているラベルのうち、その点を指すもの。
    fn label_for(editor: &Editor, point: Point) -> String {
        editor
            .hints()
            .expect("ヒントが出ている")
            .hints
            .iter()
            .find(|hint| hint.target == HintTarget::Point(point))
            .unwrap_or_else(|| panic!("{point:?} にラベルが無い"))
            .label
            .clone()
    }

    #[test]
    fn 矩形の注目点にラベルが出て選んだ点へ飛ぶ() {
        let mut editor = editor_with_rect();
        feed(&mut editor, "F");
        let hints = editor.hints().unwrap();
        assert_eq!(hints.hints.len(), 9, "角4つ、辺の中点4つ、中心");
        // ラベルは指す点そのものに置く
        assert!(
            hints
                .hints
                .iter()
                .all(|h| h.target == HintTarget::Point(h.at))
        );

        let center = label_for(&editor, Point::new(128.0, 112.0));
        feed(&mut editor, &center);
        assert!(editor.hints().is_none());
        assert_eq!(editor.cursor(), Point::new(128.0, 112.0));
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn 対象が無ければfはエラーでヒントを出さない() {
        let mut editor = editor_with_rect();
        editor.cursor = Point::new(400.0, 304.0);
        feed(&mut editor, "F");
        assert!(editor.hints().is_none());
        let message = editor.message().unwrap();
        assert!(message.is_error);
        assert_eq!(message.text, "no object under the cursor");
    }

    #[test]
    fn 回転した矩形では回転後の角へ飛び丸めない() {
        let mut editor = editor_with_rect();
        feed(&mut editor, "R30l<Esc>");
        let object = editor.document.objects().next().unwrap().clone();
        let Shape::Rect(rect) = object.shape else {
            panic!("矩形のまま");
        };
        let corner = rect.corners()[2];
        assert_ne!(corner.x % DEFAULT_GRID, 0.0, "前提: 角が格子から外れている");

        editor.cursor = object.anchor();
        feed(&mut editor, "F");
        let label = label_for(&editor, corner);
        feed(&mut editor, &label);
        assert_eq!(editor.cursor(), corner, "着地は丸めない (§3.2)");
        // 次の位置モーションで格子へ戻る
        feed(&mut editor, "l");
        assert_eq!(editor.cursor().x % DEFAULT_GRID, 0.0);
    }

    #[test]
    fn ドローモードでfで飛んだ角へ線を繋げる() {
        // 図形どうしを繋ぐための道具 (§4.1)。矩形の右下の角から線を引き出す。
        let mut editor = editor_with_rect();
        feed(&mut editor, "i");
        feed(&mut editor, "F");
        let label = label_for(&editor, Point::new(160.0, 128.0));
        feed(&mut editor, &label);
        assert_eq!(editor.mode(), Mode::Draw);
        // 1本目: 左上の角 → 右下の角
        feed(&mut editor, "<Space>");
        // 右下の角から右へ伸ばす
        feed(&mut editor, "4l<Space><Esc>");
        let object = editor.document.objects().last().unwrap();
        let Shape::Path(path) = &object.shape else {
            panic!("パスになる");
        };
        assert_eq!(
            path.elements(),
            &[
                PathEl::MoveTo(Point::new(96.0, 96.0)),
                PathEl::LineTo(Point::new(160.0, 128.0)),
                PathEl::LineTo(Point::new(192.0, 128.0)),
            ]
        );
    }

    #[test]
    fn パスは頂点と線分の中点() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "i8l<Space>4j<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "F");
        let targets: Vec<HintTarget> = editor
            .hints()
            .unwrap()
            .hints
            .iter()
            .map(|h| h.target)
            .collect();
        assert_eq!(
            targets,
            [
                (96.0, 96.0),
                (160.0, 96.0),
                (160.0, 128.0),
                (128.0, 96.0),
                (160.0, 112.0)
            ]
            .map(|(x, y)| HintTarget::Point(Point::new(x, y)))
        );
    }

    #[test]
    fn 楕円は四分点と中心() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "iE8l4j<Space><Esc>");
        // 代表点は右の四分点 (160, 112)
        editor.cursor = Point::new(160.0, 112.0);
        feed(&mut editor, "F");
        let targets: Vec<HintTarget> = editor
            .hints()
            .unwrap()
            .hints
            .iter()
            .map(|h| h.target)
            .collect();
        assert_eq!(
            targets,
            [
                (160.0, 112.0),
                (128.0, 128.0),
                (96.0, 112.0),
                (128.0, 96.0),
                (128.0, 112.0)
            ]
            .map(|(x, y)| HintTarget::Point(Point::new(x, y)))
        );
    }

    #[test]
    fn escで取り消せる() {
        let mut editor = editor_with_rect();
        feed(&mut editor, "F<Esc>");
        assert!(editor.hints().is_none());
        assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
    }

    #[test]
    fn 注目点への跳躍はジャンプリストに積む() {
        let mut editor = editor_with_rect();
        feed(&mut editor, "F");
        let label = label_for(&editor, Point::new(160.0, 128.0));
        feed(&mut editor, &label);
        feed(&mut editor, "<C-o>");
        assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
    }

    #[test]
    fn ビジュアルモードでは点へ飛び経路が選択に効く() {
        // `f` と違い、選択への追加ではなく移動。動いた経路は普通のモーションと同じく
        // 通過ルールで選択に積まれる。
        let mut editor = editor_with_rect();
        // 矩形の中心と右下の角を結ぶ線分の上に、別の線を置く
        editor.cursor = Point::new(144.0, 112.0);
        feed(&mut editor, "i2j<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);

        feed(&mut editor, "v");
        assert_eq!(editor.selection().len(), 1, "押した時点のカーソル直下");
        feed(&mut editor, "F");
        let label = label_for(&editor, Point::new(160.0, 128.0));
        feed(&mut editor, &label);
        assert_eq!(editor.cursor(), Point::new(160.0, 128.0));
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection().len(), 2, "経路が掠めた線も入る");
    }

    #[test]
    fn 重なっていればカーソルに近いほうの注目点を出す() {
        // 対象の決め方はカーソル直下と同じ (§9 の許容半径)。
        let mut editor = editor_with_rect();
        editor.cursor = Point::new(160.0, 136.0);
        feed(&mut editor, "i4l<Space><Esc>");
        editor.cursor = Point::new(160.0, 136.0);
        feed(&mut editor, "F");
        assert_eq!(
            editor.hints().unwrap().hints.len(),
            3,
            "線のほう (頂点2つと中点)"
        );
    }
}

#[cfg(test)]
mod operator_hint_tests {
    //! オペレータの後ろの `f` — `df<label>` など (§4.1、§9)。
    use super::basics::{editor_at, feed};
    use super::*;
    use crate::hint::HintTarget;

    /// (x, y) から右へ 2グリッドの線を1本描く。
    fn draw_line(editor: &mut Editor, x: f64, y: f64) {
        editor.cursor = Point::new(x, y);
        feed(editor, "i2l<Space><Esc>");
    }

    fn label_for_object(editor: &Editor, id: ObjectId) -> String {
        editor
            .hints()
            .expect("ヒントが出ている")
            .hints
            .iter()
            .find(|hint| hint.target == HintTarget::Object(id))
            .unwrap_or_else(|| panic!("{id:?} にラベルが無い"))
            .label
            .clone()
    }

    /// 葉の y の一覧 (z順)。
    fn ys(editor: &Editor) -> Vec<f64> {
        editor
            .document
            .leaves()
            .map(|leaf| leaf.bounding_box().y0)
            .collect()
    }

    /// 縦に並べた線3本 (y = 96, 160, 304)。カーソルは (0, 0)。
    fn three_lines() -> Editor {
        let mut editor = editor_at(0.0, 0.0);
        draw_line(&mut editor, 96.0, 96.0);
        draw_line(&mut editor, 96.0, 160.0);
        draw_line(&mut editor, 96.0, 304.0);
        editor.cursor = Point::new(0.0, 0.0);
        editor
    }

    #[test]
    fn dfは選んだ1つだけを消しカーソルとジャンプリストを変えない() {
        let mut editor = three_lines();
        let chosen = editor.document.nth_leaf(2).unwrap().id;
        feed(&mut editor, "df");
        let label = label_for_object(&editor, chosen);
        feed(&mut editor, &label);

        assert!(editor.hints().is_none());
        assert_eq!(ys(&editor), vec![96.0, 160.0], "間の線は残る");
        assert_eq!(editor.cursor(), Point::new(0.0, 0.0));
        assert!(editor.jumps.entries.is_empty(), "ジャンプリストに積まない");

        feed(&mut editor, "u");
        assert_eq!(ys(&editor), vec![96.0, 160.0, 304.0], "u 1回で戻る");
    }

    #[test]
    fn yfで選んだ1つをヤンクして貼れる() {
        let mut editor = three_lines();
        let chosen = editor.document.nth_leaf(1).unwrap().id;
        feed(&mut editor, "yf");
        let label = label_for_object(&editor, chosen);
        feed(&mut editor, &label);
        assert_eq!(ys(&editor), vec![96.0, 160.0, 304.0], "ヤンクは消さない");

        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "p");
        assert_eq!(editor.document.leaf_count(), 4);
        // 貼ったものはヤンク時のカーソル (0, 0) との相対配置を保って (400, 400) へ移る。
        assert_eq!(ys(&editor).last(), Some(&560.0));
    }

    #[test]
    fn オペレータのfは重なり順を1段だけ変える() {
        let mut editor = three_lines();
        let chosen = editor.document.nth_leaf(0).unwrap().id;
        feed(&mut editor, ">f");
        let label = label_for_object(&editor, chosen);
        feed(&mut editor, &label);
        assert_eq!(ys(&editor), vec![160.0, 96.0, 304.0]);

        feed(&mut editor, "u");
        let chosen = editor.document.nth_leaf(2).unwrap().id;
        feed(&mut editor, "<lt>f");
        let label = label_for_object(&editor, chosen);
        feed(&mut editor, &label);
        assert_eq!(ys(&editor), vec![96.0, 304.0, 160.0]);
    }

    #[test]
    fn cfは文字ならテキストモード図形ならドローモードへ移る() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, ":text abc<CR>");
        let text = editor.document.nth_leaf(0).unwrap().id;
        editor.cursor = Point::new(0.0, 0.0);
        feed(&mut editor, "cf");
        let label = label_for_object(&editor, text);
        feed(&mut editor, &label);
        assert_eq!(editor.mode(), Mode::Text);

        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "iR8l8j<Space><Esc>");
        let rect = editor.document.nth_leaf(0).unwrap().id;
        editor.cursor = Point::new(0.0, 0.0);
        feed(&mut editor, "cf");
        let label = label_for_object(&editor, rect);
        feed(&mut editor, &label);
        assert_eq!(editor.mode(), Mode::Draw);
        assert_eq!(
            editor.cursor(),
            Point::new(96.0, 96.0),
            "cc と同じく始点へ移る"
        );
    }

    #[test]
    fn dfのescと無いラベルは何も変えずドットも変えない() {
        let mut editor = three_lines();
        feed(&mut editor, "df");
        assert_eq!(editor.pending_display(), "df");
        feed(&mut editor, "<Esc>");
        assert!(editor.hints().is_none());
        assert_eq!(ys(&editor), vec![96.0, 160.0, 304.0]);
        assert!(editor.last_edit.is_none(), "`.` の記録は変えない");

        feed(&mut editor, "df");
        // 3候補のラベルは a s d なので、z はどのラベルにも合わない。
        feed(&mut editor, "z");
        let message = editor.message().unwrap();
        assert!(message.is_error);
        assert_eq!(message.text, "no such hint");
        assert_eq!(ys(&editor), vec![96.0, 160.0, 304.0]);
        assert!(editor.last_edit.is_none());

        // そのあと `f` は普通のジャンプに戻る。
        feed(&mut editor, "f");
        assert_eq!(editor.hints().unwrap().hints.len(), 3);
        let label = editor.hints().unwrap().hints[1].label.clone();
        feed(&mut editor, &label);
        assert_eq!(editor.cursor(), Point::new(96.0, 160.0));
    }

    #[test]
    fn dfのあとのドットはカーソル直下を消す() {
        let mut editor = three_lines();
        editor.cursor = Point::new(96.0, 96.0);
        let chosen = editor.document.nth_leaf(2).unwrap().id;
        feed(&mut editor, "df");
        let label = label_for_object(&editor, chosen);
        feed(&mut editor, &label);
        assert_eq!(ys(&editor), vec![96.0, 160.0]);

        feed(&mut editor, ".");
        assert_eq!(ys(&editor), vec![160.0], "カーソル直下を消す");

        // カーソル直下に何も無ければエラー。
        feed(&mut editor, ".");
        let message = editor.message().unwrap();
        assert!(message.is_error);
        assert_eq!(message.text, "no object under the cursor");
        assert_eq!(ys(&editor), vec![160.0]);
    }

    #[test]
    fn オペレータのfはfocusと隠したレイヤーを対象にしない() {
        let mut editor = editor_at(0.0, 0.0);
        draw_line(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 160.0);
        feed(&mut editor, "o2l<Space><Esc>");
        editor.cursor = Point::new(0.0, 0.0);

        feed(&mut editor, ":set focus<CR>df");
        let hints = editor.hints().unwrap();
        assert_eq!(hints.hints.len(), 1, "今のレイヤーの図形だけ");
        let HintTarget::Object(id) = hints.hints[0].target else {
            panic!("オブジェクトを指す");
        };
        assert_eq!(
            editor.document.layer_of(id),
            Some(editor.document.active_layer())
        );
        feed(&mut editor, "<Esc>");

        // オペレータの付かない `f` の候補は変えない。
        feed(&mut editor, "f");
        assert_eq!(editor.hints().unwrap().hints.len(), 2);
        feed(&mut editor, "<Esc>");

        // 隠したレイヤーにはラベルを付けない。
        feed(&mut editor, ":set nofocus<CR>:layerhide 1<CR>df");
        assert_eq!(editor.hints().unwrap().hints.len(), 1);
        feed(&mut editor, "<Esc>");
        feed(&mut editor, ":layerhide 2<CR>df");
        assert!(editor.hints().is_none());
        assert_eq!(editor.message().unwrap().text, "no objects to jump to");
    }

    #[test]
    fn cfで画像を選ぶとエラーがステータスラインに出る() {
        let path =
            std::env::temp_dir().join(format!("vink-operator-hint-{}.png", std::process::id()));
        std::fs::write(&path, crate::image::tests::png(16, 16)).unwrap();
        let mut editor = editor_at(0.0, 0.0);
        feed(&mut editor, &format!(":image {}<CR>", path.display()));
        let id = editor.document.nth_leaf(0).unwrap().id;
        editor.cursor = Point::new(400.0, 400.0);
        feed(&mut editor, "cf");
        let label = label_for_object(&editor, id);
        feed(&mut editor, &label);

        let message = editor.message().unwrap();
        assert!(message.is_error);
        assert_eq!(message.text, "c works on a single path, shape or text");
        assert_eq!(editor.mode(), Mode::Normal);
        assert_eq!(editor.document.leaf_count(), 1, "画像は消えない");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn マクロにdfを録って再生できる() {
        let mut editor = three_lines();
        feed(&mut editor, "qa");
        feed(&mut editor, "df");
        // 3本なので先頭のラベルは a。先頭を消す。
        feed(&mut editor, "a");
        feed(&mut editor, "q");
        assert_eq!(ys(&editor), vec![160.0, 304.0]);

        // 再生すると残りの先頭も同じく a なので、もう1本消える。
        feed(&mut editor, "@a");
        assert_eq!(ys(&editor), vec![304.0]);
        feed(&mut editor, "@a");
        assert!(ys(&editor).is_empty());
    }

    #[test]
    fn オペレータのfはshowcmdにdfと出る() {
        let mut editor = three_lines();
        for (keys, shown) in [
            ("df", "df"),
            ("yf", "yf"),
            (">f", ">f"),
            ("<lt>f", "<f"),
            ("cf", "cf"),
        ] {
            feed(&mut editor, keys);
            assert_eq!(editor.pending_display(), shown, "{keys}");
            feed(&mut editor, "<Esc>");
            assert_eq!(editor.pending_display(), "", "{keys}");
        }
        // 普通の `f` は今までどおり何も出さない。ビジュアルの `f` も同じ。
        feed(&mut editor, "f");
        assert_eq!(editor.pending_display(), "");
        feed(&mut editor, "<Esc>");
        feed(&mut editor, "vf");
        assert_eq!(editor.pending_display(), "");
        feed(&mut editor, "<Esc><Esc>");
    }
}

#[cfg(test)]
mod tree_tests {
    //! 木になったドキュメント (M11) の上での操作。グループの中の図形も、画面で見た位置で
    //! 掴み、画面で見た向きに動く (§9 の「座標系の取り違えに注意」)。
    use super::basics::feed;
    use super::*;
    use crate::document::{Group, Node, ROOT};

    /// 図形の入ったグループを (200, 104) へ運び、90° 回した文書。
    ///
    /// - 0: グループの外の線 (40,40)-(56,40)
    /// - 1: 線 (0,0)-(32,0) → キャンバスでは (200,104)-(200,136) の縦線
    /// - 2: 矩形 (8,-48)-(40,-32) → キャンバスでは x 232..248, y 112..144
    /// - 3: グループの外の線 (40,400)-(56,400)
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0">
        <path d="M40,40 L56,40" stroke="#000000"/>
        <g transform="translate(200 104) rotate(90)">
          <path d="M0,0 L32,0" stroke="#000000"/>
          <rect x="8" y="-48" width="32" height="16" stroke="#000000"/>
        </g>
        <path d="M40,400 L56,400" stroke="#000000"/>
      </g>
    </svg>"##;

    fn editor() -> Editor {
        Editor {
            document: crate::svg::from_svg(SVG).unwrap(),
            ..Editor::default()
        }
    }

    fn leaf_id(editor: &Editor, n: usize) -> ObjectId {
        editor.document.nth_leaf(n).unwrap().id
    }

    fn anchor(editor: &Editor, n: usize) -> Point {
        editor.document.leaves().nth(n).unwrap().anchor()
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    fn layer(editor: &Editor) -> &Group {
        editor.document.layers().next().unwrap()
    }

    fn group_id(editor: &Editor) -> ObjectId {
        match &layer(editor).children[1] {
            Node::Group(group) => group.id,
            other => panic!("グループのはず: {other:?}"),
        }
    }

    #[test]
    fn 回したグループの中の線を画面で見た位置で掴む() {
        let mut editor = editor();
        editor.cursor = Point::new(200.0, 120.0);
        assert_eq!(editor.object_under_cursor(), Some(leaf_id(&editor, 1)));
        // 回す前の位置 (横線) には何もない。
        editor.cursor = Point::new(216.0, 104.0);
        assert_eq!(editor.object_under_cursor(), None);
    }

    #[test]
    fn wは葉だけをグループの中まで前順で辿りキャンバスの代表点へ着く() {
        let mut editor = editor();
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
        let mut editor = editor();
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
        let mut editor = editor();
        let (line, group) = (leaf_id(&editor, 1), group_id(&editor));
        editor.cursor = Point::new(200.0, 120.0);
        feed(&mut editor, "x");
        assert_eq!(
            editor.document.location(leaf_id(&editor, 1)),
            Some((group, 0))
        );
        feed(&mut editor, "u");
        assert_eq!(editor.document.location(line), Some((group, 0)));
        assert!(close(anchor(&editor, 1), Point::new(200.0, 104.0)));
    }

    #[test]
    fn 子がすべて消えるとグループごと消えundoで変換ごと戻る() {
        let mut editor = editor();
        let group = group_id(&editor);
        let before = crate::svg::to_svg(&editor.document);
        // 縦線と矩形を囲んで消す。
        editor.cursor = Point::new(184.0, 96.0);
        feed(&mut editor, "<C-v>9l7jd");
        assert_eq!(editor.document.leaf_count(), 2);
        assert!(!editor.document.contains(group), "空のグループは残さない");
        assert_eq!(layer(&editor).children.len(), 2);
        feed(&mut editor, "u");
        assert_eq!(crate::svg::to_svg(&editor.document), before);
        feed(&mut editor, "<C-r>");
        assert!(!editor.document.contains(group));
    }

    #[test]
    fn グループの中の図形をmで動かすと画面の向きに動く() {
        let mut editor = editor();
        let group = group_id(&editor);
        editor.cursor = Point::new(200.0, 120.0);
        feed(&mut editor, "m3l");
        // プレビューも画面の向き。
        let shown: Vec<Point> = editor.visible_leaves().map(|leaf| leaf.anchor()).collect();
        assert!(close(shown[1], Point::new(224.0, 104.0)), "{shown:?}");
        feed(&mut editor, "<Esc>");
        assert!(close(anchor(&editor, 1), Point::new(224.0, 104.0)));
        assert!(close(editor.cursor(), Point::new(224.0, 120.0)));
        // グループの中に留まる。
        assert_eq!(
            editor.document.location(leaf_id(&editor, 1)),
            Some((group, 0))
        );
        feed(&mut editor, "u");
        assert!(close(anchor(&editor, 1), Point::new(200.0, 104.0)));
    }

    #[test]
    fn グループの中の矩形を回しても矩形のまま中心も動かない() {
        let mut editor = editor();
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
        let mut editor = editor();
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
        let mut editor = editor();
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
            Some(layer(&editor).id)
        );
        let Shape::Rect(rect) = pasted.shape else {
            panic!("矩形のまま")
        };
        assert!((rect.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        assert!(close(anchor(&editor, 4), Point::new(400.0, 304.0)));
        let b = editor.document.leaf(pasted.id).unwrap().bounding_box();
        assert!((b.width() - 16.0).abs() < 1e-9 && (b.height() - 32.0).abs() < 1e-9);
    }

    #[test]
    fn 重なり順はグループの中だけで変える() {
        let mut editor = editor();
        let (line, rect, group) = (leaf_id(&editor, 1), leaf_id(&editor, 2), group_id(&editor));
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
            Some(layer(&editor).id)
        );
        assert_ne!(editor.document.location(group).map(|(p, _)| p), Some(ROOT));
    }

    #[test]
    fn 注目点はキャンバス座標で出る() {
        let mut editor = editor();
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
        let mut editor = Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            ..Editor::default()
        };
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
        let mut editor = editor();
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
}

#[cfg(test)]
mod group_tests {
    //! グループの機能 (M11): 作図のまとめ、`ag`、`:group` `:ungroup`、グループの変形。
    use super::basics::feed;
    use super::*;
    use crate::document::{Group, Node};

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    fn layer(editor: &Editor) -> &Group {
        editor.document.layers().next().unwrap()
    }

    /// レイヤーの直下を「葉なら o、グループなら g(子の数)」で並べる。
    fn top_level(editor: &Editor) -> String {
        layer(editor)
            .children
            .iter()
            .map(|node| match node {
                Node::Object(_) => "o".to_string(),
                Node::Group(group) => format!("g{}", group.children.len()),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn anchors(editor: &Editor) -> Vec<Point> {
        editor.document.leaves().map(|leaf| leaf.anchor()).collect()
    }

    fn group(editor: &Editor, index: usize) -> &Group {
        match &layer(editor).children[index] {
            Node::Group(group) => group,
            other => panic!("グループのはず: {other:?}"),
        }
    }

    /// 2つの線をまとめたグループと、離れたところの線1本。
    ///
    /// - グループ: (96,96)-(112,96) と (96,112)-(112,112)。カーソルは (96,96) に戻す
    /// - 線: (96,304)-(112,304)
    fn editor_with_group() -> Editor {
        let mut editor = basics::editor_at(96.0, 96.0);
        feed(&mut editor, "i2l<Space>2h2j<CR>2l<Space><Esc>");
        editor.cursor = Point::new(96.0, 304.0);
        feed(&mut editor, "i2l<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);
        editor
    }

    #[test]
    fn 一回の作図で二つ以上できたら一つのグループに束ねる() {
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = basics::editor_at(96.0, 96.0);
        feed(&mut editor, "i2l<Space><CR>2j2l<Space><Esc>");
        assert_eq!(top_level(&editor), "g2");
        feed(&mut editor, "u");
        assert_eq!(top_level(&editor), "", "区切りの前の図形も一緒に消える");
        feed(&mut editor, "<C-r>");
        assert_eq!(top_level(&editor), "g2");
    }

    #[test]
    fn 区切りが三つでもundo一回で戻る() {
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = basics::editor_at(96.0, 96.0);
        feed(&mut editor, "i2l<Space>2j<Space><Esc>");
        assert_eq!(top_level(&editor), "o");
        feed(&mut editor, "u");
        assert_eq!(top_level(&editor), "");
    }

    #[test]
    fn 作図のundoはその前の編集を巻き込まない() {
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = basics::editor_at(96.0, 96.0);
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
        Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(96.0, 112.0),
            ..Editor::default()
        }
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
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(96.0, 96.0),
            ..Editor::default()
        };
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
        let mut editor = Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(200.0, 104.0),
            ..Editor::default()
        };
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
}

#[cfg(test)]
mod layer_tests {
    //! レイヤー (M11、最小限): `o` と `:layer`。
    use super::basics::feed;
    use super::*;

    /// レイヤーの名前と葉の数を下から。
    fn layers(editor: &Editor) -> Vec<(String, usize)> {
        editor
            .document
            .layers()
            .map(|layer| {
                let count = editor.document.leaves_in(layer.id).count();
                (layer.name.clone().unwrap_or_default(), count)
            })
            .collect()
    }

    fn named(list: &[(&str, usize)]) -> Vec<(String, usize)> {
        list.iter().map(|(n, c)| (n.to_string(), *c)).collect()
    }

    fn message(editor: &Editor) -> Option<&str> {
        editor.message().map(|m| m.text.as_str())
    }

    #[test]
    fn oは今のレイヤーの上に新しいレイヤーを作ってそこへ描く() {
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = basics::editor_at(96.0, 96.0);
        feed(&mut editor, "o2l<Esc>");
        assert_eq!(layers(&editor), named(&[("layer0", 0)]));
        // 区切りをまたいで最初に確定したときに作る。
        feed(&mut editor, "o<CR>2l<Space><Esc>");
        assert_eq!(layers(&editor), named(&[("layer0", 0), ("layer1", 1)]));
    }

    #[test]
    fn oのundoでレイヤーごと消え今のレイヤーが下へ戻る() {
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = basics::editor_at(96.0, 96.0);
        feed(&mut editor, "o2l<Space><CR>2j<Space><Esc>");
        assert_eq!(layers(&editor), named(&[("layer0", 0), ("layer1", 2)]));
        feed(&mut editor, "u");
        assert_eq!(layers(&editor), named(&[("layer0", 0)]));
    }

    #[test]
    fn layerで番号か名前で切り替える() {
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = basics::editor_at(96.0, 96.0);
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
        let mut editor = Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(96.0, 96.0),
            ..Editor::default()
        };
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
        let mut editor = basics::editor_at(96.0, 96.0);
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
}

#[cfg(test)]
mod focus_tests {
    //! `:set focus` (§4.4): 今のレイヤーのほかを薄く描き、選択とオペレータを今のレイヤーに限る。
    use super::basics::feed;
    use super::*;

    /// 今のレイヤーにある葉の y の一覧 (下から)。
    fn ys_in(editor: &Editor, index: usize) -> Vec<f64> {
        let layer = editor.document.layers().nth(index).unwrap().id;
        editor
            .document
            .leaves_in(layer)
            .map(|leaf| leaf.bounding_box().y0)
            .collect()
    }

    fn message(editor: &Editor) -> Option<&str> {
        editor.message().map(|m| m.text.as_str())
    }

    /// layer0 に y = 96 の線、layer1 に y = 160 の線。今のレイヤーは layer1、カーソルは
    /// layer0 の線の始点。
    fn two_layers() -> Editor {
        let mut editor = basics::editor_at(96.0, 96.0);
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
}

mod layer_ops_tests {
    //! レイヤーの操作の残り (§4.4): `:tolayer` `:layermove` `:layername` `:layerdelete`、
    //! 表示とロック。
    use super::basics::feed;
    use super::*;

    /// レイヤーの名前と葉の数を下から。
    fn layers(editor: &Editor) -> Vec<(String, usize)> {
        editor
            .document
            .layers()
            .map(|layer| {
                let count = editor.document.leaves_in(layer.id).count();
                (layer.name.clone().unwrap_or_default(), count)
            })
            .collect()
    }

    fn named(list: &[(&str, usize)]) -> Vec<(String, usize)> {
        list.iter().map(|(n, c)| (n.to_string(), *c)).collect()
    }

    fn message(editor: &Editor) -> Option<&str> {
        editor.message().map(|m| m.text.as_str())
    }

    /// layer0 に y = 96 の線、layer1 に y = 160 の線。今のレイヤーは layer1、カーソルは
    /// layer0 の線の始点。
    fn two_layers() -> Editor {
        let mut editor = basics::editor_at(96.0, 96.0);
        feed(&mut editor, "i2l<Space><Esc>");
        editor.cursor = Point::new(96.0, 160.0);
        feed(&mut editor, "o2l<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);
        editor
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
        let mut editor = Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(96.0, 96.0),
            ..Editor::default()
        };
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
}

#[cfg(test)]
mod bench {
    //! 当たり判定とヒントの計測 (§9 の性能)。
    //! `cargo test --release -- --ignored --nocapture 当たり判定の時間` で走らせる。
    use super::*;
    use std::fmt::Write as _;
    use std::hint::black_box;
    use std::time::Instant;

    /// 楕円を `count` 個、格子に並べた SVG。`groups` が 1 より大きければ、その数の
    /// `<g>` に分けて入れ、それぞれ少し回して平行移動する (木の辿りと逆変換の分を測る)。
    fn ellipses_svg(count: usize, groups: usize) -> String {
        let mut svg = String::from(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4000\" height=\"4000\"><g id=\"layer0\">",
        );
        let per_group = count.div_ceil(groups.max(1));
        for i in 0..count {
            if groups > 1 && i % per_group == 0 {
                if i > 0 {
                    svg.push_str("</g>");
                }
                svg.push_str("<g transform=\"translate(8 8) rotate(3)\">");
            }
            let (x, y) = ((i % 70) as f64 * 56.0 + 40.0, (i / 70) as f64 * 48.0 + 40.0);
            write!(
                svg,
                "<ellipse cx=\"{x}\" cy=\"{y}\" rx=\"20\" ry=\"12\" stroke=\"#000000\"/>"
            )
            .unwrap();
        }
        if groups > 1 {
            svg.push_str("</g>");
        }
        svg.push_str("</g></svg>");
        svg
    }

    /// 頂点 `vertices` 個のジグザグのパスを `count` 個並べた SVG。
    fn paths_svg(count: usize, vertices: usize) -> String {
        let mut svg = String::from(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4000\" height=\"4000\"><g id=\"layer0\">",
        );
        for i in 0..count {
            let (x0, y0) = ((i % 40) as f64 * 96.0 + 16.0, (i / 40) as f64 * 96.0 + 16.0);
            let mut d = format!("M{x0},{y0}");
            for v in 1..vertices {
                let x = x0 + 64.0 * v as f64 / vertices as f64;
                let y = y0 + if v % 2 == 0 { 0.0 } else { 16.0 };
                write!(d, " L{x},{y}").unwrap();
            }
            write!(svg, "<path d=\"{d}\" stroke=\"#000000\"/>").unwrap();
        }
        svg.push_str("</g></svg>");
        svg
    }

    fn editor_of(svg: &str) -> Editor {
        Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            ..Editor::default()
        }
    }

    fn per_call(label: &str, rounds: u32, mut f: impl FnMut()) {
        f();
        let t = Instant::now();
        for _ in 0..rounds {
            f();
        }
        let us = t.elapsed().as_secs_f64() * 1e6 / f64::from(rounds);
        println!("{label}: {us:.1}µs");
    }

    #[test]
    #[ignore = "計測用。release で手で走らせる"]
    fn 当たり判定の時間() {
        for (label, groups) in [("平ら", 1), ("回したグループ 50 個", 50)] {
            for count in [1000, 5000] {
                let mut editor = editor_of(&ellipses_svg(count, groups));
                let start = Point::new(1000.0, 1000.0);
                per_call(&format!("楕円 {count} 個 ({label}) w 1回"), 200, || {
                    editor.cursor = start;
                    black_box(editor.run(Action::Move(Motion::NextObject(1)))).ok();
                });
                // `f` の中身。ラベルは 676 個までしか振れないので、代表点だけを測る。
                per_call(
                    &format!("楕円 {count} 個 ({label}) 代表点を全部"),
                    200,
                    || {
                        let anchors: Vec<Point> =
                            editor.document.leaves().map(|leaf| leaf.anchor()).collect();
                        black_box(anchors);
                    },
                );
            }
        }
        for vertices in [2, 20, 200] {
            let mut editor = editor_of(&paths_svg(1000, vertices));
            editor.cursor = Point::new(1000.0, 1000.0);
            per_call(
                &format!("パス 1000 個 頂点 {vertices} カーソル直下"),
                200,
                || {
                    black_box(editor.object_under_cursor());
                },
            );
        }
    }
}

#[cfg(test)]
mod image_tests {
    //! 画像の配置と変形 (M12)。
    use super::basics::{editor_at, feed};
    use super::*;
    use crate::document::Shape;

    /// 一時ディレクトリに PNG を書き、そのパスを返す。名前はテストごとに変える。
    fn png_file(name: &str, width: u16, height: u16) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("vink-{name}-{}.png", std::process::id()));
        std::fs::write(&path, crate::image::tests::png(width, height)).unwrap();
        path
    }

    fn image_count(editor: &Editor) -> usize {
        editor
            .document
            .objects()
            .filter(|object| matches!(object.shape, Shape::Image(_)))
            .count()
    }

    fn first_leaf(editor: &Editor) -> (Point, Point) {
        let leaf = editor.document.leaves().next().expect("葉がある");
        (leaf.anchor(), leaf.end_point())
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    #[test]
    fn imageはカーソルを左上にして置きundoで消える() {
        let path = png_file("place", 32, 24);
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":image {}<CR>", path.display()));

        let message = editor.message().expect("知らせが出る");
        assert!(!message.is_error, "{}", message.text);
        assert!(message.text.contains("32x24"), "{}", message.text);
        assert_eq!(image_count(&editor), 1);
        assert_eq!(
            first_leaf(&editor),
            (Point::new(80.0, 80.0), Point::new(112.0, 104.0)),
            "代表点は左上、末尾は右下。1 画素がキャンバスの 1 単位"
        );
        assert!(editor.is_modified());

        feed(&mut editor, "u");
        assert_eq!(image_count(&editor), 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 読めないファイルはエラーで何も置かない() {
        let path = std::env::temp_dir().join(format!("vink-not-image-{}.png", std::process::id()));
        std::fs::write(&path, b"plain text").unwrap();
        let mut editor = editor_at(80.0, 80.0);

        for command in [
            format!(":image {}<CR>", path.display()),
            ":image /nonexistent/vink.png<CR>".to_owned(),
            ":image<CR>".to_owned(),
        ] {
            feed(&mut editor, &command);
            assert!(editor.message().is_some_and(|m| m.is_error), "{command}");
        }
        assert_eq!(editor.document.leaf_count(), 0);
        assert!(!editor.is_modified());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 画像は縁で掴んで動かせる() {
        let path = png_file("move", 32, 24);
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":image {}<CR>", path.display()));

        feed(&mut editor, "m4l<CR>");
        assert_eq!(first_leaf(&editor).0, Point::new(112.0, 80.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 画像の中ほどでは掴まない() {
        // 塗った図形と同じく縁だけで当たる。下敷きにした画像が操作を吸わないように (§9)。
        let path = png_file("inside", 64, 64);
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":image {}<CR>", path.display()));

        editor.cursor = Point::new(112.0, 112.0);
        feed(&mut editor, "x");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(image_count(&editor), 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 画像を回すと向きごと回る() {
        let path = png_file("rotate", 32, 24);
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":image {}<CR>", path.display()));

        // 左上を支点に時計回りに 90°。右下 (+32, +24) は (-24, +32) へ移る。
        feed(&mut editor, "r90l<CR>");
        let (anchor, end) = first_leaf(&editor);
        assert!(close(anchor, Point::new(80.0, 80.0)), "{anchor:?}");
        assert!(close(end, Point::new(56.0, 112.0)), "{end:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 画像を拡大すると縦横とも伸びる() {
        let path = png_file("scale", 32, 24);
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":image {}<CR>", path.display()));

        feed(&mut editor, ":scale 200%<CR>");
        let bounds = editor.document.leaves().next().unwrap().bounding_box();
        assert!((bounds.width() - 64.0).abs() < 1e-6, "{bounds:?}");
        assert!((bounds.height() - 48.0).abs() < 1e-6, "{bounds:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 画像はwとeとyとpで他の図形と同じに扱える() {
        let path = png_file("motions", 32, 24);
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":image {}<CR>", path.display()));

        editor.cursor = Point::new(0.0, 0.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor, Point::new(80.0, 80.0));
        feed(&mut editor, "e");
        assert_eq!(editor.cursor, Point::new(112.0, 104.0));

        feed(&mut editor, "yy");
        editor.cursor = Point::new(200.0, 200.0);
        feed(&mut editor, "p");
        assert_eq!(image_count(&editor), 2);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 画像を書き出して開き直しても同じ画像が戻る() {
        let png = png_file("roundtrip", 32, 24);
        let svg = std::env::temp_dir().join(format!("vink-image-{}.svg", std::process::id()));
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":image {}<CR>", png.display()));
        feed(&mut editor, "r90l<CR>");
        feed(&mut editor, &format!(":w {}<CR>", svg.display()));
        let before = editor.document.objects().next().unwrap().shape.clone();

        feed(&mut editor, ":enew!<CR>");
        assert_eq!(editor.document.leaf_count(), 0);
        feed(&mut editor, &format!(":e {}<CR>", svg.display()));

        let after = editor.document.objects().next().unwrap().shape.clone();
        let (Shape::Image(before), Shape::Image(after)) = (before, after) else {
            panic!("画像のまま戻るはず");
        };
        assert_eq!(before.data, after.data);
        for (a, b) in before
            .affine
            .as_coeffs()
            .iter()
            .zip(after.affine.as_coeffs())
        {
            assert!((a - b).abs() < 1e-6);
        }
        let _ = std::fs::remove_file(&png);
        let _ = std::fs::remove_file(&svg);
    }
    fn background_bounds(editor: &Editor) -> kurbo::Rect {
        editor
            .document
            .background
            .as_ref()
            .expect("下敷きがある")
            .bounding_box()
    }

    #[test]
    fn backgroundは縦横比を保ってキャンバスに収め中央に敷く() {
        // 40x20 を 800x600 に収めると 20 倍の 800x400。上下に 100 ずつ空く。
        let path = png_file("background-fit", 40, 20);
        let mut editor = editor_at(80.0, 80.0);
        assert_eq!(editor.document.canvas, kurbo::Size::new(800.0, 600.0));
        feed(&mut editor, &format!(":background {}<CR>", path.display()));

        let message = editor.message().expect("知らせが出る");
        assert!(!message.is_error, "{}", message.text);
        assert!(message.text.contains("40x20"), "{}", message.text);
        let bounds = background_bounds(&editor);
        for (got, want) in [
            (bounds.x0, 0.0),
            (bounds.y0, 100.0),
            (bounds.x1, 800.0),
            (bounds.y1, 500.0),
        ] {
            assert!((got - want).abs() < 1e-6, "{bounds:?}");
        }
        assert_eq!(editor.document.leaf_count(), 0, "下敷きは木に入らない");
        assert!(editor.is_modified());

        feed(&mut editor, ":background<CR>");
        assert!(
            editor
                .message()
                .is_some_and(|m| m.text == "background: 40x20")
        );

        feed(&mut editor, "u");
        assert!(editor.document.background.is_none());
        assert!(!editor.is_modified());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 下敷きはモーションでも操作でも掴まない() {
        let path = png_file("background-ignored", 40, 20);
        let mut editor = editor_at(400.0, 300.0);
        feed(&mut editor, &format!(":background {}<CR>", path.display()));

        // 縁の上 (左端) に立っても x は当たらない。
        editor.cursor = Point::new(0.0, 300.0);
        feed(&mut editor, "x");
        assert!(editor.message().is_some_and(|m| m.is_error));
        editor.cursor = Point::new(400.0, 300.0);
        feed(&mut editor, "w");
        assert_eq!(
            editor.cursor,
            Point::new(400.0, 300.0),
            "w の行き先にならない"
        );
        assert!(editor.document.background.is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn backgroundは差し替えられnobackgroundで外しuで戻る() {
        let wide = png_file("background-wide", 40, 20);
        let tall = png_file("background-tall", 20, 40);
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":background {}<CR>", wide.display()));
        feed(&mut editor, &format!(":background {}<CR>", tall.display()));
        // 20x40 は 15 倍の 300x600 で、左右に 250 ずつ空く。
        assert!((background_bounds(&editor).x0 - 250.0).abs() < 1e-6);

        feed(&mut editor, ":nobackground<CR>");
        assert!(editor.document.background.is_none());
        feed(&mut editor, "u");
        assert!((background_bounds(&editor).x0 - 250.0).abs() < 1e-6);
        feed(&mut editor, "u");
        assert!(
            (background_bounds(&editor).y0 - 100.0).abs() < 1e-6,
            "前の下敷きに戻る"
        );
        let _ = std::fs::remove_file(&wide);
        let _ = std::fs::remove_file(&tall);
    }

    #[test]
    fn 下敷きが無いときと読めないときはエラーで何も変えない() {
        let mut editor = editor_at(80.0, 80.0);
        for command in [
            ":background<CR>",
            ":nobackground<CR>",
            ":background /nonexistent/vink.png<CR>",
        ] {
            feed(&mut editor, command);
            assert!(editor.message().is_some_and(|m| m.is_error), "{command}");
        }
        assert!(editor.document.background.is_none());
        assert!(!editor.is_modified());
    }

    #[test]
    fn 下敷きを書き出して開き直しても同じ下敷きが戻りenewで消える() {
        let png = png_file("background-roundtrip", 40, 20);
        let svg = std::env::temp_dir().join(format!("vink-background-{}.svg", std::process::id()));
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":background {}<CR>", png.display()));
        feed(&mut editor, &format!(":w {}<CR>", svg.display()));
        let before = editor.document.background.clone().unwrap();

        feed(&mut editor, ":enew!<CR>");
        assert!(editor.document.background.is_none());
        feed(&mut editor, &format!(":e {}<CR>", svg.display()));

        let after = editor
            .document
            .background
            .clone()
            .expect("下敷きとして戻る");
        assert_eq!(before.data, after.data);
        for (a, b) in before
            .affine
            .as_coeffs()
            .iter()
            .zip(after.affine.as_coeffs())
        {
            assert!((a - b).abs() < 1e-6);
        }
        assert_eq!(editor.document.leaf_count(), 0, "図形として読まない");
        let _ = std::fs::remove_file(&png);
        let _ = std::fs::remove_file(&svg);
    }

    #[test]
    fn 下敷きの表示を切り替えても下敷きは残る() {
        let path = png_file("background-visible", 40, 20);
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, &format!(":background {}<CR>", path.display()));
        assert!(editor.show_background, "既定は表示する");

        feed(&mut editor, ":set nobackgroundvisible<CR>");
        assert!(!editor.show_background);
        assert!(editor.document.background.is_some(), "隠しても消さない");
        feed(&mut editor, ":set backgroundvisible!<CR>");
        assert!(editor.show_background);
        feed(&mut editor, ":set backgroundvisible!<CR>");
        assert!(!editor.show_background);
        feed(&mut editor, ":set backgroundvisible<CR>");
        assert!(editor.show_background);

        // 見え方の設定なので、履歴にも未保存にも乗らない。
        feed(&mut editor, "u");
        assert!(editor.document.background.is_none());
        assert!(!editor.is_modified());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 下敷きの濃さを0から1まで変えられる() {
        let mut editor = Editor::default();
        assert_eq!(editor.background_opacity, 0.5);
        feed(&mut editor, ":set backgroundopacity=0.25<CR>");
        assert_eq!(editor.background_opacity, 0.25);
        feed(&mut editor, ":set backgroundopacity=1<CR>");
        assert_eq!(editor.background_opacity, 1.0);
        feed(&mut editor, ":set backgroundopacity=0<CR>");
        assert_eq!(editor.background_opacity, 0.0);
        for bad in ["1.5", "-0.1", "abc", "NaN", ""] {
            feed(&mut editor, &format!(":set backgroundopacity={bad}<CR>"));
            assert!(
                editor.message().is_some_and(|m| m.is_error),
                "{bad:?} はエラー"
            );
            assert_eq!(editor.background_opacity, 0.0, "{bad:?} は値を変えない");
        }
        assert!(!editor.is_modified(), ":set は履歴に積まない");
    }
}

#[cfg(test)]
mod text_tests {
    //! 文字 (M13)。置く・フォントと大きさ・変形・IME。
    use super::basics::{editor_at, feed};
    use super::*;
    use crate::document::{Shape, Text};
    use crate::text::BUNDLED_FAMILY;

    fn texts(editor: &Editor) -> Vec<Text> {
        editor
            .document
            .objects()
            .filter_map(|object| match &object.shape {
                Shape::Text(text) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
    }

    #[test]
    fn textでカーソルの位置に置く() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, ":text こんにちは 世界<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());

        let placed = texts(&editor);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].content, "こんにちは 世界");
        assert_eq!(placed[0].family, BUNDLED_FAMILY);
        assert_eq!(placed[0].size, crate::text::DEFAULT_SIZE);
        let leaf = editor.document.leaves().next().unwrap();
        assert_eq!(
            leaf.anchor(),
            Point::new(80.0, 80.0),
            "代表点はベースラインの始まり"
        );
        assert!(leaf.end_point().x > 80.0, "末尾はベースラインの終わり");

        // 色は塗り。既定のペンは線だけなので、線の色を塗りへ回す。
        let style = editor.document.objects().next().unwrap().style;
        assert_eq!(style.fill, editor.default_style.stroke);
        assert_eq!(style.stroke, None);

        feed(&mut editor, "u");
        assert!(texts(&editor).is_empty());
    }

    #[test]
    fn 本文の無いtextはエラー() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, ":text<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert!(!editor.is_modified());
    }

    #[test]
    fn ペンのフォントと大きさで置く() {
        let mut editor = editor_at(80.0, 80.0);
        feed(
            &mut editor,
            ":set fontsize=40<CR>:set font=noto sans jp<CR>",
        );
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert_eq!(
            editor.text_font, BUNDLED_FAMILY,
            "表記は見つかった名前に揃える"
        );
        feed(&mut editor, ":set fill=#ff0000<CR>:text a<CR>");

        let text = &texts(&editor)[0];
        assert_eq!(text.size, 40.0);
        let style = editor.document.objects().next().unwrap().style;
        assert_eq!(
            style.fill, editor.default_style.fill,
            "塗りのペンがあればそれを使う"
        );

        for bad in [":set font=no such font<CR>", ":set fontsize=0<CR>"] {
            feed(&mut editor, bad);
            assert!(editor.message().is_some_and(|m| m.is_error), "{bad}");
        }
        assert_eq!(editor.text_size, 40.0);
    }

    #[test]
    fn fontsizeは対象の文字に効きドットで繰り返せる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, ":text abc<CR>");
        editor.cursor = Point::new(80.0, 160.0);
        feed(&mut editor, ":text def<CR>");

        editor.cursor = Point::new(80.0, 80.0);
        feed(&mut editor, ":fontsize 48<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        editor.cursor = Point::new(80.0, 160.0);
        feed(&mut editor, ".");
        assert!(texts(&editor).iter().all(|t| t.size == 48.0));

        feed(&mut editor, "u");
        assert_eq!(texts(&editor)[1].size, crate::text::DEFAULT_SIZE);
    }

    #[test]
    fn 文字の無い対象にfontはエラーで何も変えない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "i4l<Space><Esc>");
        feed(&mut editor, ":font Noto Sans JP<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
        feed(&mut editor, ":font no such font<CR>");
        assert!(editor.message().is_some_and(|m| m.is_error));
    }

    #[test]
    fn 同じフォントを指しても履歴に積まない() {
        let mut editor = editor_at(80.0, 80.0);
        let path = std::env::temp_dir().join(format!("vink-same-font-{}.svg", std::process::id()));
        feed(
            &mut editor,
            &format!(":text abc<CR>:w {}<CR>", path.display()),
        );
        assert!(!editor.is_modified());
        feed(&mut editor, &format!(":font {BUNDLED_FAMILY}<CR>"));
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert!(!editor.is_modified());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 字の箱の中ならどこでも掴める() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, ":text abcdef<CR>");
        // ベースラインより少し上、字と字の間あたり。
        editor.cursor = Point::new(96.0, 72.0);
        feed(&mut editor, "x");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert!(texts(&editor).is_empty());
    }

    #[test]
    fn 文字はwとeで指せる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, ":text abc<CR>");
        let end = editor.document.leaves().next().unwrap().end_point();
        editor.cursor = Point::new(0.0, 0.0);
        feed(&mut editor, "w");
        assert_eq!(editor.cursor, Point::new(80.0, 80.0));
        feed(&mut editor, "e");
        // カーソルはグリッドに吸着するので、末尾に最も近い交点。
        assert!((editor.cursor.x - end.x).abs() <= editor.grid / 2.0 + 1e-9);
    }

    #[test]
    fn 文字を動かし回し伸ばしても大きさの値は変えない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, ":text abc<CR>");
        feed(&mut editor, "m4l<CR>");
        assert_eq!(
            editor.document.leaves().next().unwrap().anchor(),
            Point::new(112.0, 80.0)
        );

        feed(&mut editor, "r90l<CR>");
        let leaf = editor.document.leaves().next().unwrap();
        assert!(
            close(leaf.anchor(), Point::new(112.0, 80.0)),
            "{:?}",
            leaf.anchor()
        );
        let end = leaf.end_point();
        assert!(
            (end.x - 112.0).abs() < 1e-6 && end.y > 80.0,
            "下向きに並ぶ: {end:?}"
        );

        let before = editor.document.leaves().next().unwrap().bounding_box();
        feed(&mut editor, ":scale 200%<CR>");
        let after = editor.document.leaves().next().unwrap().bounding_box();
        assert!((after.height() - before.height() * 2.0).abs() < 1e-6);
        assert_eq!(
            texts(&editor)[0].size,
            crate::text::DEFAULT_SIZE,
            "伸びは変換に入る"
        );
    }

    #[test]
    fn imeで確定した文字はコマンドラインに入る() {
        let mut editor = editor_at(80.0, 80.0);
        editor.feed_text("無視される");
        assert!(!editor.accepts_text(), "ノーマルモードでは受けない");

        feed(&mut editor, ":text ");
        assert!(editor.accepts_text());
        editor.set_preedit("にほん");
        assert_eq!(editor.command_preedit(), "にほん");
        editor.feed_text("日本");
        assert_eq!(
            editor.command_preedit(),
            "",
            "確定すると変換中の文字は消える"
        );
        feed(&mut editor, "語<CR>");

        assert_eq!(texts(&editor)[0].content, "日本語");
        assert!(!editor.accepts_text());
    }

    #[test]
    fn tでカーソルの位置から打ちescで置く() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "t");
        assert_eq!(editor.mode(), Mode::Text);
        assert!(editor.accepts_text());
        feed(&mut editor, "hjkl w<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(!editor.accepts_text());
        assert_eq!(
            editor.cursor,
            Point::new(80.0, 80.0),
            "打つ字でカーソルは動かない"
        );

        let placed = texts(&editor);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].content, "hjkl w");
        assert_eq!(
            editor.document.leaves().next().unwrap().anchor(),
            Point::new(80.0, 80.0)
        );
        feed(&mut editor, "u");
        assert!(texts(&editor).is_empty(), "打った文字は undo 1回で消える");
    }

    #[test]
    fn 文字の上でtを押しても新しい文字になる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "tabc<Esc>");
        editor.cursor = Point::new(88.0, 80.0);
        feed(&mut editor, "txyz<Esc>");
        let placed = texts(&editor);
        assert_eq!(placed.len(), 2, "ずらして重ねられる");
        assert_eq!(placed[0].content, "abc");
        assert_eq!(placed[1].content, "xyz");
    }

    #[test]
    fn 何も打たずに抜ければ何も置かない() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "tab<BS><BS><Esc>");
        assert!(texts(&editor).is_empty());
        assert!(!editor.is_modified());
    }

    #[test]
    fn 打つ位置を左右に動かして途中に足し消す() {
        let mut editor = editor_at(80.0, 80.0);
        feed(
            &mut editor,
            "tace<Left>d<Left><Left>b<Right><Right><BS><Esc>",
        );
        assert_eq!(texts(&editor)[0].content, "abce");

        // 左右の端より先へは行かない。多バイトの字もまたぐ。
        feed(
            &mut editor,
            "t日本<Left><Left><Left>x<Right><Right><Right>y<Esc>",
        );
        assert_eq!(texts(&editor)[1].content, "x日本y");
    }

    #[test]
    fn enterは同じ文字の中の改行() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "tab<CR>cd<Esc>");
        let placed = texts(&editor);
        assert_eq!(placed.len(), 1, "改行しても1つの文字");
        assert_eq!(placed[0].content, "ab\ncd");
        let one_line = crate::text::layout("ab", BUNDLED_FAMILY, crate::text::DEFAULT_SIZE).bounds;
        let bounds = placed[0].local_bounds();
        assert!(
            bounds.height() > one_line.height() * 1.5,
            "2行ぶんの高さ: {bounds:?}"
        );
    }

    #[test]
    fn 打つ位置は改行のあとの行の頭へ移る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "tab");
        let first = editor.typing_preview().unwrap().caret;
        assert!(first.x > 0.0 && first.y == 0.0, "{first:?}");
        feed(&mut editor, "<CR>");
        let second = editor.typing_preview().unwrap().caret;
        assert_eq!(second.x, 0.0);
        assert!(second.y > 0.0, "次の行のベースライン: {second:?}");
        assert_eq!(
            editor.typing_caret().unwrap(),
            Point::new(80.0, 80.0 + second.y),
            "キャンバス座標の打つ位置"
        );
    }

    #[test]
    fn 打っているあいだimeの文字を受ける() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "ta");
        editor.set_preedit("にほん");
        let preview = editor.typing_preview().unwrap();
        assert_eq!(preview.text.content, "aにほん", "変換中の字も見せる");
        let (start, end, _) = preview.preedit.expect("下線の範囲");
        assert!(start > 0.0 && end > start && preview.caret.x == end);

        editor.feed_text("日本");
        editor.set_preedit("");
        assert!(editor.typing_preview().unwrap().preedit.is_none());
        feed(&mut editor, "<Esc>");
        assert_eq!(texts(&editor)[0].content, "a日本");
    }

    #[test]
    fn 打った文字はマクロで繰り返せる() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "qatq");
        editor.feed_text("あ");
        feed(&mut editor, "<Esc>q");
        editor.cursor = Point::new(80.0, 160.0);
        feed(&mut editor, "@a");
        let texts = texts(&editor);
        assert_eq!(texts.len(), 2);
        assert!(texts.iter().all(|t| t.content == "qあ"), "{texts:?}");
    }

    /// `abc` を (80, 80) に置き、カーソルを字の上へ置いたエディタ。
    fn editor_with_abc() -> Editor {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, ":text abc<CR>");
        editor.cursor = Point::new(84.0, 76.0);
        editor
    }

    #[test]
    fn aで文字の末尾から打ち足す() {
        let mut editor = editor_with_abc();
        feed(&mut editor, "a");
        assert_eq!(editor.mode(), Mode::Text);
        let id = editor.document.objects().next().unwrap().id;
        assert_eq!(
            editor.typing_target(),
            Some(id),
            "打っているあいだ元の文字は描かない"
        );
        feed(&mut editor, "de<Esc>");
        assert_eq!(editor.mode(), Mode::Normal);
        let placed = texts(&editor);
        assert_eq!(placed.len(), 1, "新しい文字は増えない");
        assert_eq!(placed[0].content, "abcde");
        assert!(close(
            placed[0].affine * Point::ORIGIN,
            Point::new(80.0, 80.0)
        ));
        assert_eq!(editor.typing_target(), None);

        feed(&mut editor, "u");
        assert_eq!(texts(&editor)[0].content, "abc", "書き換えは1回の undo");
    }

    #[test]
    fn aで打つ位置を動かして途中に足す() {
        let mut editor = editor_with_abc();
        feed(&mut editor, "a<Left><Left>X<BS>Y<Esc>");
        assert_eq!(texts(&editor)[0].content, "aYbc");
    }

    #[test]
    fn aで何も変えずに抜ければ履歴に積まない() {
        let mut editor = editor_with_abc();
        feed(&mut editor, ":w! /dev/null<CR>");
        let saved = editor.is_modified();
        feed(&mut editor, "a<Esc>");
        assert_eq!(editor.is_modified(), saved);
        feed(&mut editor, "u");
        assert!(texts(&editor).is_empty(), "u は :text を取り消す");
    }

    #[test]
    fn 何も無ければaはエラー() {
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "a");
        assert!(editor.message().is_some_and(|m| m.is_error));
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn ccで文字を空にして打ち直す() {
        let mut editor = editor_with_abc();
        feed(&mut editor, ":fill #ff0000<CR>");
        let before = texts(&editor)[0].clone();
        let style = editor.document.objects().next().unwrap().style;
        feed(&mut editor, "cc");
        assert_eq!(editor.mode(), Mode::Text);
        assert_eq!(editor.typing_preview().unwrap().text.content, "");
        feed(&mut editor, "xyz<Esc>");
        let after = texts(&editor);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].content, "xyz");
        assert_eq!(after[0].affine, before.affine, "置き場所はそのまま");
        assert_eq!(after[0].size, before.size);
        assert_eq!(
            editor.document.objects().next().unwrap().style,
            style,
            "色もそのまま"
        );

        feed(&mut editor, "u");
        assert_eq!(texts(&editor)[0].content, "abc");
    }

    #[test]
    fn 打ち直して空のまま抜ければ文字を消す() {
        let mut editor = editor_with_abc();
        feed(&mut editor, "cc<Esc>");
        assert!(texts(&editor).is_empty());
        feed(&mut editor, "u");
        assert_eq!(texts(&editor)[0].content, "abc");
    }

    #[test]
    fn ビジュアルで選んだ文字をcで打ち直す() {
        let mut editor = editor_with_abc();
        feed(&mut editor, "v");
        assert_eq!(editor.mode(), Mode::Visual);
        feed(&mut editor, "c");
        assert_eq!(editor.mode(), Mode::Text);
        feed(&mut editor, "Z<Esc>");
        assert_eq!(texts(&editor)[0].content, "Z");
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn cは文字1つだけを対象にとる() {
        let mut editor = editor_with_abc();
        feed(&mut editor, ":text def<CR>");
        // 同じ場所に2つ重なっている。ビジュアルで両方を選ぶと打ち直せない。
        editor.cursor = Point::new(40.0, 40.0);
        feed(&mut editor, "<C-v>12l8j");
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection().len(), 2);
        feed(&mut editor, "c");
        assert!(
            editor
                .message()
                .is_some_and(|m| m.is_error && m.text.contains("single")),
            "{:?}",
            editor.message()
        );
        assert_eq!(editor.mode(), Mode::Visual, "選択は残る");
    }

    #[test]
    fn 打ち直しはドットで繰り返さない() {
        let mut editor = editor_with_abc();
        feed(&mut editor, ":fill #ff0000<CR>ccxyz<Esc>");
        editor.cursor = Point::new(200.0, 200.0);
        feed(&mut editor, ":text ghi<CR>");
        editor.cursor = Point::new(204.0, 196.0);
        // `.` は打ち直しではなく、その前の `:fill` を繰り返す。
        feed(&mut editor, ".");
        assert_eq!(editor.mode(), Mode::Normal);
        let contents: Vec<String> = texts(&editor).into_iter().map(|t| t.content).collect();
        assert_eq!(contents, ["xyz", "ghi"]);
        let ghi = editor.document.objects().nth(1).unwrap().style;
        let abc = editor.document.objects().next().unwrap().style;
        assert_eq!(ghi.fill, abc.fill);
    }

    #[test]
    fn グループの中の文字にもaで打ち足す() {
        let mut editor = editor_with_abc();
        feed(&mut editor, ":group<CR>");
        let world_before = editor.document.leaves().next().unwrap().anchor();
        feed(&mut editor, "a!<Esc>");
        assert_eq!(texts(&editor)[0].content, "abc!");
        assert_eq!(
            editor.document.leaves().next().unwrap().anchor(),
            world_before
        );
    }

    #[test]
    fn imeの文字もマクロに入る() {
        let mut editor = editor_at(80.0, 80.0);
        feed(&mut editor, "qa:text ");
        editor.feed_text("あい");
        feed(&mut editor, "<CR>q");
        editor.cursor = Point::new(80.0, 160.0);
        feed(&mut editor, "@a");
        let texts = texts(&editor);
        assert_eq!(texts.len(), 2);
        assert!(texts.iter().all(|t| t.content == "あい"));
    }
}

#[cfg(test)]
mod path_edit_tests {
    //! パスの `a` (末尾から描き足す) と、図形の `c` (消して描き直す) (§4.2)。
    use super::basics::{editor_at, feed};
    use super::*;
    use crate::document::ROOT;
    use kurbo::PathEl;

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
        Editor {
            document: crate::svg::from_svg(SVG).unwrap(),
            ..Editor::default()
        }
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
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
        let mut editor = Editor {
            document: crate::svg::from_svg(ONE).unwrap(),
            ..Editor::default()
        };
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
        let mut editor = editor();
        editor.cursor = Point::new(32.0, 32.0);
        feed(&mut editor, "<C-v>4l24j");
        assert_eq!(editor.selection().len(), 2);
        feed(&mut editor, "c");
        assert!(error(&editor).is_some_and(|text| text.contains("single")));
        assert_eq!(editor.mode(), Mode::Visual, "選択は残る");
        feed(&mut editor, "<Esc>");

        let path = std::env::temp_dir().join(format!("vink-change-{}.png", std::process::id()));
        std::fs::write(&path, crate::image::tests::png(32, 24)).unwrap();
        let mut editor = editor_at(400.0, 400.0);
        feed(&mut editor, &format!(":image {}<CR>", path.display()));
        let _ = std::fs::remove_file(&path);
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
}

#[cfg(test)]
mod curve_tests {
    //! ドローモードの `B` (通る点から曲線を描く) (§4.2)。
    use super::basics::{editor_at, feed};
    use super::*;
    use kurbo::{ParamCurve, ParamCurveNearest, PathEl, PathSeg};

    fn only_path(editor: &Editor) -> BezPath {
        let objects: Vec<&Object> = editor.document.objects().collect();
        assert_eq!(objects.len(), 1, "{objects:?}");
        match &objects[0].shape {
            Shape::Path(path) => path.clone(),
            other => panic!("パスのはず: {other:?}"),
        }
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
}

mod point_edit_tests {
    //! ノーマルの `B` (パスの頂点と制御点の編集) (§4.7)。
    use super::basics::{editor_at, feed};
    use super::*;
    use kurbo::PathEl;

    fn only_path(editor: &Editor) -> BezPath {
        let objects: Vec<&Object> = editor.document.objects().collect();
        assert_eq!(objects.len(), 1, "{objects:?}");
        match &objects[0].shape {
            Shape::Path(path) => path.clone(),
            other => panic!("パスのはず: {other:?}"),
        }
    }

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

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-6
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
}

mod segment_tests {
    //! `~` (区間の直線と曲線の切り替え) (§4.1)。
    use super::basics::{editor_at, editor_with_shapes, feed};
    use super::*;
    use kurbo::{ParamCurve, PathEl};

    fn only_path(editor: &Editor) -> BezPath {
        let objects: Vec<&Object> = editor.document.objects().collect();
        assert_eq!(objects.len(), 1, "{objects:?}");
        match &objects[0].shape {
            Shape::Path(path) => path.clone(),
            other => panic!("パスのはず: {other:?}"),
        }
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
        let mut editor = editor_at(80.0, 80.0);
        // 曲線2区間のあとに直線。
        feed(&mut editor, "iB4l4k<Space>4l4j<Space>P4l<Space><Esc>");
        editor.cursor = Point::new(160.0, 80.0);
        feed(&mut editor, "~");
        let path = only_path(&editor);
        assert_eq!(kinds(&path), "MCCC");
        let (PathEl::CurveTo(_, c2, joint), PathEl::CurveTo(c1, _, _)) =
            (path.elements()[2], path.elements()[3])
        else {
            unreachable!()
        };
        assert!(
            collinear_opposite(c2 - joint, c1 - joint),
            "{c2:?} {joint:?} {c1:?}"
        );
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
}

mod layer_object_tests {
    //! `al` (§4.1、§4.3): レイヤーの葉すべてを指す目的語と、ビジュアルでの選択。
    use super::basics::feed;
    use super::*;

    fn message(editor: &Editor) -> Option<&str> {
        editor.message().map(|m| m.text.as_str())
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
    fn two_layers() -> Editor {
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
        Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(96.0, 112.0),
            ..Editor::default()
        }
    }

    #[test]
    fn dalはレイヤーの葉を消すがレイヤーは残す() {
        let mut editor = two_layers();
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
        let mut editor = two_layers();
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
        let mut editor = Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(96.0, 96.0),
            ..Editor::default()
        };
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
        let mut editor = two_layers();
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
        let mut editor = two_layers();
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
        let mut editor = two_layers();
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
        let mut editor = two_layers();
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
        let mut editor = two_layers();
        feed(&mut editor, ":layerhide 1<CR>");
        feed(&mut editor, "dal");
        assert_eq!(message(&editor), Some("no object under the cursor"));
        let bottom = editor.document.layers().next().unwrap().id;
        assert_eq!(editor.document.leaves_in(bottom).count(), 3, "消えていない");
    }

    #[test]
    fn calは対象が1つでなければエラー() {
        let mut editor = two_layers();
        feed(&mut editor, "cal");
        assert_eq!(
            message(&editor),
            Some("c works on a single path, shape or text")
        );
        assert_eq!(leaf_ys(&editor).len(), 5);
        // 葉が1つだけのレイヤーなら、消して描き直しに入る。
        let mut editor = basics::editor_at(96.0, 96.0);
        feed(&mut editor, "i2l<Space><Esc>");
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "cal");
        assert_eq!(editor.mode(), Mode::Draw);
        // 何も描かずに抜ければ文字・図形は消えたまま。
        feed(&mut editor, "<Esc>");
        assert_eq!(editor.document.leaf_count(), 0);
    }
}

mod named_selection_tests {
    //! 名前つき選択 (§4.1、§4.3): `"<reg>` で覚え、`"<reg>v` で戻す。
    use super::basics::feed;
    use super::*;

    fn message(editor: &Editor) -> Option<&str> {
        editor.message().map(|m| m.text.as_str())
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
        Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(96.0, 96.0),
            ..Editor::default()
        }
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
        let mut editor = Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(88.0, 88.0),
            ..Editor::default()
        };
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
}

#[cfg(test)]
mod popup_tests {
    use super::*;
    use crate::editor::popup::{default_palette, hex_color};
    use crate::input::key::Key;

    fn feed(editor: &mut Editor, keys: &str) {
        for key in Key::parse_seq(keys).unwrap() {
            editor.feed_key(key);
        }
    }

    fn draw_line(editor: &mut Editor) {
        feed(editor, "i2l<Space><Esc>");
    }

    fn two_lines(editor: &mut Editor) {
        feed(editor, "i2l<Space><Esc>4j2h");
        feed(editor, "i2l<Space><Esc>");
    }

    fn popup(editor: &Editor) -> &Popup {
        editor.popup().expect("ポップアップが開いていない")
    }

    fn title(editor: &Editor) -> &str {
        popup(editor).title.as_deref().expect("題が無い")
    }

    fn error_text(editor: &Editor) -> String {
        let message = editor.message().expect("エラーが出ていない");
        assert!(message.is_error, "エラーではない: {}", message.text);
        message.text.clone()
    }

    /// 選択の枠の位置から、何番目の色を選んでいるか。
    fn selected_index(editor: &Editor) -> usize {
        let (x, y) = popup(editor)
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::Frame { x, y, .. } => Some((*x, *y)),
                _ => None,
            })
            .expect("選択の枠が無い");
        let step = 26.0;
        let col = ((x + 1.0) / step).round() as usize;
        let row = ((y + 1.0) / step).round() as usize;
        row * 8 + col
    }

    #[test]
    fn 既定の色表は灰8色と彩度の高い24色を8列4行に並べる() {
        let mut editor = Editor::default();
        draw_line(&mut editor);
        feed(&mut editor, ":fill<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        let popup = popup(&editor);
        assert_eq!(popup.title.as_deref(), Some("#000000"));
        assert_eq!(popup.commands.len(), 33, "32色と選択の枠");
        let swatches: Vec<(f64, f64, Color)> = popup
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Swatch { x, y, color, .. } => Some((*x, *y, *color)),
                _ => None,
            })
            .collect();
        assert_eq!(swatches.len(), 32);
        for (index, &(x, y, _)) in swatches.iter().enumerate() {
            let (col, row) = (index % 8, index / 8);
            assert_eq!(x, col as f64 * 26.0);
            assert_eq!(y, row as f64 * 26.0);
        }
        let c = |color: Color| color.to_rgba8();
        for &(_, _, color) in &swatches[..8] {
            let c = c(color);
            assert_eq!((c.r, c.g, c.b), (c.r, c.r, c.r), "灰である");
        }
        for &(_, _, color) in &swatches[8..] {
            let c = c(color);
            let max = c.r.max(c.g).max(c.b);
            let min = c.r.min(c.g).min(c.b);
            assert!(max - min > 100, "彩度が高い: {c:?}");
        }
        assert_eq!(selected_index(&editor), 0);
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(!editor.accepts_text());
    }

    #[test]
    fn 色選択はhjklと矢印で端で止まり題が変わる() {
        let mut editor = Editor::default();
        draw_line(&mut editor);
        feed(&mut editor, ":fill<CR>");
        let palette = default_palette();
        assert_eq!(title(&editor), hex_color(palette[0]));
        for keys in ["h", "k"] {
            feed(&mut editor, keys);
            assert_eq!(selected_index(&editor), 0, "{keys}");
        }
        feed(&mut editor, "l");
        assert_eq!(selected_index(&editor), 1);
        assert_eq!(title(&editor), hex_color(palette[1]));
        feed(&mut editor, "j");
        assert_eq!(selected_index(&editor), 9);
        assert_eq!(title(&editor), hex_color(palette[9]));
        feed(&mut editor, "l<Right><Down><Left><Up>");
        assert_eq!(selected_index(&editor), 10);
        // 右端で止まる。
        feed(&mut editor, "lllll");
        assert_eq!(selected_index(&editor), 15);
        feed(&mut editor, "l");
        assert_eq!(selected_index(&editor), 15);
        // 下端で止まる。
        feed(&mut editor, "jj");
        assert_eq!(selected_index(&editor), 31);
        feed(&mut editor, "j");
        assert_eq!(selected_index(&editor), 31);
        assert_eq!(title(&editor), hex_color(palette[31]));
        // 上端で止まる。
        feed(&mut editor, "kkkkk");
        assert_eq!(selected_index(&editor), 7);
        feed(&mut editor, "k");
        assert_eq!(selected_index(&editor), 7);
    }

    #[test]
    fn 色選択で確定すると塗りが変わりundoで戻る() {
        let mut editor = Editor::default();
        draw_line(&mut editor);
        feed(&mut editor, ":fill<CR>");
        feed(&mut editor, "lllll<CR>");
        assert!(editor.popup().is_none());
        assert!(editor.message().is_none(), "{:?}", editor.message());
        let palette = default_palette();
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().style.fill,
            Some(palette[5])
        );
        feed(&mut editor, "u");
        assert_eq!(editor.document.nth_leaf(0).unwrap().style.fill, None);
    }

    #[test]
    fn 色選択の確定はビジュアルの選択を消費し取り消しは保つ() {
        let mut editor = Editor::default();
        two_lines(&mut editor);
        feed(&mut editor, "v4k");
        assert_eq!(editor.selection().len(), 2);
        feed(&mut editor, ":fill<CR>");
        assert!(editor.popup().is_some());
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection().len(), 2, "開いているあいだは選択を保つ");
        feed(&mut editor, "<Esc>");
        assert!(editor.popup().is_none());
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert_eq!(editor.mode(), Mode::Visual, "取り消すとビジュアルへ戻る");
        assert_eq!(editor.selection().len(), 2);
        assert_eq!(fills(&editor), [None, None]);

        feed(&mut editor, ":fill<CR>");
        feed(&mut editor, "lll<CR>");
        assert!(editor.popup().is_none());
        assert_eq!(editor.mode(), Mode::Normal, "確定で選択を消費する");
        assert!(editor.selection().is_empty());
        let palette = default_palette();
        assert_eq!(fills(&editor), [Some(palette[3]), Some(palette[3])]);
        feed(&mut editor, "u");
        assert_eq!(fills(&editor), [None, None], "1回の undo で戻る");
    }

    fn fills(editor: &Editor) -> Vec<Option<Color>> {
        editor.document.objects().map(|o| o.style.fill).collect()
    }

    #[test]
    fn 色選択で確定した塗りはドットで繰り返せる() {
        let mut editor = Editor::default();
        two_lines(&mut editor);
        // カーソルは2本目の終点にいる。
        feed(&mut editor, ":fill<CR>");
        feed(&mut editor, "llll<CR>");
        let palette = default_palette();
        assert_eq!(fills(&editor), [None, Some(palette[4])]);
        feed(&mut editor, "4k.");
        assert_eq!(fills(&editor), [Some(palette[4]), Some(palette[4])]);
    }

    #[test]
    fn 色選択を開いて取り消してもドットの対象は変わらない() {
        let mut editor = Editor::default();
        draw_line(&mut editor);
        feed(&mut editor, ":fill #00ff00<CR>");
        feed(&mut editor, ":fill<CR>");
        feed(&mut editor, "<Esc>");
        assert!(editor.popup().is_none());
        feed(&mut editor, ".");
        assert!(editor.popup().is_none(), "`.` は窓を開かない");
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().style.fill,
            Some(Color::from_rgb8(0, 255, 0))
        );

        // 前の編集が無ければ、`.` はエラーのまま。
        let mut editor = Editor::default();
        draw_line(&mut editor);
        feed(&mut editor, ":fill<CR><Esc>.");
        assert_eq!(error_text(&editor), "nothing to repeat");
    }

    #[test]
    fn 対象がなければfillとstrokeは窓を開かずエラー() {
        let mut editor = Editor::default();
        for command in [":fill<CR>", ":stroke<CR>"] {
            feed(&mut editor, command);
            assert_eq!(error_text(&editor), "no object under the cursor");
            assert!(editor.popup().is_none(), "{command}");
        }
        assert_eq!(editor.default_style, Style::default());

        // ビジュアルで選択が空なら、選択のエラーのまま。
        let mut editor = Editor::default();
        draw_line(&mut editor);
        feed(&mut editor, "20jv:fill<CR>");
        assert_eq!(error_text(&editor), "nothing selected");
        assert!(editor.popup().is_none());
        assert_eq!(editor.mode(), Mode::Visual);
    }

    #[test]
    fn strokeの色選択は色だけを変え幅は保つ() {
        let mut editor = Editor::default();
        draw_line(&mut editor);
        feed(&mut editor, ":stroke #00ff00 5<CR>");
        feed(&mut editor, ":stroke<CR>");
        feed(&mut editor, "ll<CR>");
        let palette = default_palette();
        let style = editor.document.nth_leaf(0).unwrap().style;
        assert_eq!(style.stroke, Some(palette[2]));
        assert_eq!(style.stroke_width, 5.0);
        assert_eq!(style.fill, None);
        feed(&mut editor, "u");
        let style = editor.document.nth_leaf(0).unwrap().style;
        assert_eq!(style.stroke, Some(Color::from_rgb8(0, 255, 0)));
        assert_eq!(style.stroke_width, 5.0);
    }

    #[test]
    fn setの空の値はペンの色選択を開き履歴に積まない() {
        let mut editor = Editor::default();
        let palette = default_palette();
        feed(&mut editor, ":set fill=<CR>");
        assert!(editor.message().is_none(), "{:?}", editor.message());
        assert_eq!(title(&editor), "#000000");
        feed(&mut editor, "lll<CR>");
        assert!(editor.popup().is_none());
        assert_eq!(editor.default_style.fill, Some(palette[3]));
        assert!(!editor.is_modified(), "ペンはドキュメントの編集ではない");

        // 今のペンの色が色表にあれば、それを最初に選ぶ。
        feed(&mut editor, ":set fill=<CR>");
        assert_eq!(title(&editor), hex_color(palette[3]));
        feed(&mut editor, "h<Esc>");
        assert!(editor.popup().is_none());
        assert_eq!(
            editor.default_style.fill,
            Some(palette[3]),
            "取り消しは変えない"
        );

        feed(&mut editor, ":set stroke=<CR>");
        assert_eq!(title(&editor), "#000000");
        feed(&mut editor, "llll<CR>");
        assert_eq!(editor.default_style.stroke, Some(palette[4]));
        assert!(!editor.is_modified());
    }

    #[test]
    fn ビジュアルからのsetの色選択も確定で選択を消費する() {
        let mut editor = Editor::default();
        two_lines(&mut editor);
        feed(&mut editor, "v4k:set fill=<CR>");
        assert_eq!(editor.mode(), Mode::Visual);
        feed(&mut editor, "<CR>");
        assert!(editor.popup().is_none());
        assert_eq!(editor.mode(), Mode::Normal);
        assert!(editor.selection().is_empty());
        assert_eq!(editor.default_style.fill, Some(default_palette()[0]));
    }

    #[test]
    fn setの使い方と補完に色選択の形が入る() {
        let mut editor = Editor::default();
        feed(&mut editor, ":set<CR>");
        let message = error_text(&editor);
        assert!(message.contains("fill=[#RRGGBB|none]"), "{message}");
        assert!(message.contains("stroke=[#RRGGBB|none]"), "{message}");
        let vocabulary = editor.vocabulary();
        assert!(vocabulary.settings.iter().any(|s| s == "fill="));
        assert!(vocabulary.settings.iter().any(|s| s == "stroke="));
    }
}

#[cfg(test)]
mod count_error_tests {
    //! カウントを使わない操作に 2 以上のカウントを付けたときのエラー (§4.1)。
    use super::basics::{editor_at, feed};
    use super::*;

    fn message(editor: &Editor) -> Option<&str> {
        editor.message().map(|m| m.text.as_str())
    }

    /// (x, y) から右へ 2グリッドの線を1本描く。
    fn draw_line(editor: &mut Editor, x: f64, y: f64) {
        editor.cursor = Point::new(x, y);
        feed(editor, "i2l<Space><Esc>");
    }

    /// 縦に並べた線2本。カーソルは上の線の始点。
    fn two_lines() -> Editor {
        let mut editor = Editor::default();
        draw_line(&mut editor, 96.0, 96.0);
        draw_line(&mut editor, 96.0, 112.0);
        editor.cursor = Point::new(96.0, 96.0);
        editor
    }

    /// 外側のグループ = [線 (96,96), 内側のグループ = [線 (96,112), 線 (96,128)]]
    /// と、離れたところの線1本。カーソルは内側のグループの中。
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
        Editor {
            document: crate::svg::from_svg(svg).unwrap(),
            cursor: Point::new(96.0, 112.0),
            ..Editor::default()
        }
    }

    #[test]
    fn 使わないカウントはエラーになり何も変えない() {
        // dd
        let mut editor = two_lines();
        feed(&mut editor, "3dd");
        assert_eq!(message(&editor), Some("count is not allowed with dd"));
        assert_eq!(editor.document.leaf_count(), 2);
        assert_eq!(editor.mode(), Mode::Normal);
        assert_eq!(editor.cursor(), Point::new(96.0, 96.0));

        // x
        let mut editor = two_lines();
        feed(&mut editor, "3x");
        assert_eq!(message(&editor), Some("count is not allowed with x"));
        assert_eq!(editor.document.leaf_count(), 2);

        // p — レジスタに控えていても貼らない
        let mut editor = two_lines();
        feed(&mut editor, "yy");
        assert!(editor.register.is_some());
        feed(&mut editor, "3p");
        assert_eq!(message(&editor), Some("count is not allowed with p"));
        assert_eq!(editor.document.leaf_count(), 2);

        // u — 履歴を戻さない
        let mut editor = two_lines();
        feed(&mut editor, "3u");
        assert_eq!(message(&editor), Some("count is not allowed with u"));
        assert_eq!(editor.document.leaf_count(), 2);
        assert!(editor.is_modified());

        // al
        let mut editor = two_lines();
        feed(&mut editor, "2dal");
        assert_eq!(message(&editor), Some("count is not allowed with dal"));
        assert_eq!(editor.document.leaf_count(), 2);

        // オペレータの後ろのカウント
        let mut editor = two_lines();
        feed(&mut editor, "d3$");
        assert_eq!(message(&editor), Some("count is not allowed with d$"));
        assert_eq!(editor.document.leaf_count(), 2);
        assert_eq!(editor.cursor(), Point::new(96.0, 96.0));
    }

    #[test]
    fn ビジュアルでも使わないカウントはエラーで選択を残す() {
        let mut editor = two_lines();
        feed(&mut editor, "v");
        let selection = editor.selection().to_vec();
        assert_eq!(selection.len(), 1);
        feed(&mut editor, "3d");
        assert_eq!(message(&editor), Some("count is not allowed with d"));
        assert_eq!(editor.document.leaf_count(), 2);
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection(), selection.as_slice());

        let mut editor = two_lines();
        feed(&mut editor, "v");
        let selection = editor.selection().to_vec();
        assert_eq!(selection.len(), 1);
        feed(&mut editor, "2al");
        assert_eq!(message(&editor), Some("count is not allowed with al"));
        assert_eq!(editor.mode(), Mode::Visual);
        assert_eq!(editor.selection(), selection.as_slice());
    }

    #[test]
    fn カウントを使う操作は今までどおり動く() {
        // 1dd
        let mut editor = Editor::default();
        draw_line(&mut editor, 96.0, 96.0);
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "1dd");
        assert_eq!(editor.document.leaf_count(), 0);

        // 3>>
        let mut editor = Editor::default();
        for i in 0..4 {
            draw_line(&mut editor, 96.0, 96.0 + 16.0 * i as f64);
        }
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "3>>");
        let ys: Vec<f64> = editor.document.objects().map(|o| o.anchor().y).collect();
        assert_eq!(ys, vec![112.0, 128.0, 144.0, 96.0]);

        // 3@a
        let mut editor = editor_at(96.0, 96.0);
        feed(&mut editor, "qalq");
        editor.cursor = Point::new(96.0, 96.0);
        feed(&mut editor, "3@a");
        assert_eq!(editor.cursor(), Point::new(120.0, 96.0));

        // d2ag
        let mut editor = nested();
        feed(&mut editor, "d2ag");
        assert_eq!(editor.document.leaf_count(), 1);
        assert_eq!(
            editor.document.nth_leaf(0).unwrap().anchor(),
            Point::new(96.0, 304.0)
        );

        // 3zi
        let mut editor = Editor::default();
        feed(&mut editor, "3zi");
        assert!((editor.view.zoom() - 1.25_f64.powi(3)).abs() < 1e-9);

        // 10G
        let mut editor = editor_at(96.0, 304.0);
        feed(&mut editor, "10G");
        assert_eq!(editor.cursor(), Point::new(96.0, 80.0));

        // 3dw
        let mut editor = Editor::default();
        for i in 0..4 {
            draw_line(&mut editor, 96.0 + 200.0 * i as f64, 96.0);
        }
        editor.cursor = Point::new(0.0, 400.0);
        feed(&mut editor, "3dw");
        assert_eq!(editor.document.leaf_count(), 1);
        assert_eq!(editor.document.nth_leaf(0).unwrap().anchor().x, 696.0);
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
}
