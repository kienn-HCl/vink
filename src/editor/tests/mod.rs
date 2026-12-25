//! エディタのテスト。打鍵を流して振る舞いを確かめる。
//!
//! 機能ごとにファイルを分け、ここには複数のファイルで使う部品だけを置く。書き方の方針は
//! docs/testing.md。

use super::ex::parse_color;
use super::popup::{default_palette, hex_color};
use super::*;
use crate::document::{DEFAULT_CANVAS, Group, Object, ROOT, RotatedRect, Text};
use crate::image::tests::png;
use crate::input::keymap::{Bind, Keymap};
use crate::test_support::{TempDir, feed};
use crate::text::BUNDLED_FAMILY;
use kurbo::{ParamCurve, ParamCurveNearest, PathEl, PathSeg};
use peniko::Color;

mod action;
mod bench;
mod command_line;
mod draw;
mod file;
mod group;
mod hint;
mod image;
mod layer;
mod macros;
mod motion;
mod object_motion;
mod operate;
mod path_edit;
mod points;
mod popup;
mod repeat;
mod restack;
mod style;
mod text;
mod transform;
mod view;
mod visual;

const GREEN: Color = Color::from_rgb8(0, 255, 0);

// --- エディタを用意する ---

fn editor_at(x: f64, y: f64) -> Editor {
    Editor {
        cursor: Point::new(x, y),
        ..Editor::default()
    }
}

/// SVG を開き、カーソルを置いたエディタ。
fn editor_from_svg(svg: &str, x: f64, y: f64) -> Editor {
    Editor {
        document: crate::svg::from_svg(svg).unwrap(),
        ..editor_at(x, y)
    }
}

/// レイヤーを差し替えて図形を並べる。z順は引数の順。
fn editor_with_shapes(shapes: Vec<Shape>) -> Editor {
    let mut editor = Editor::default();
    let mut layer = editor.document.new_layer("layer0");
    for shape in shapes {
        layer.push(editor.document.new_object(shape, Style::default()));
    }
    editor.document.replace_layers(vec![layer]);
    editor
}

/// 縦に並べた矩形 `count` 個。i 番目の代表点は (96, 96 + 80i)。カーソルは 0 番目の代表点。
fn editor_with_rects(count: usize) -> Editor {
    let shapes = (0..count)
        .map(|i| {
            let y = 96.0 + 80.0 * i as f64;
            Shape::rect(Rect::new(96.0, y, 160.0, y + 32.0))
        })
        .collect();
    let mut editor = editor_with_shapes(shapes);
    on(&mut editor, 0);
    editor
}

/// [`editor_with_rects`] の i 番目に作った矩形の代表点へカーソルを置く。
fn on(editor: &mut Editor, i: usize) {
    editor.cursor = Point::new(96.0, 96.0 + 80.0 * i as f64);
}

/// (x, y) から右へ 2グリッドの線を1本描く。描き終わるとカーソルは終点に残る。
///
/// 始点はグリッドの倍数に置く。代表点 (= 始点) も自動的に交点に乗る。
fn draw_line(editor: &mut Editor, x: f64, y: f64) {
    assert_eq!(x % DEFAULT_GRID, 0.0, "始点はグリッド交点に置く");
    assert_eq!(y % DEFAULT_GRID, 0.0, "始点はグリッド交点に置く");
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

// --- 状態を読む ---

fn message(editor: &Editor) -> Option<&str> {
    editor.message().map(|m| m.text.as_str())
}

/// ステータスラインにエラーが出ているか。
fn has_error(editor: &Editor) -> bool {
    editor.message().is_some_and(|m| m.is_error)
}

/// カーソル直下のオブジェクトが z順で何番目か。
fn z_under_cursor(editor: &Editor) -> Option<usize> {
    let id = editor.object_under_cursor()?;
    editor.document.leaves().position(|leaf| leaf.id() == id)
}

/// 葉の代表点 (キャンバス座標) を z順に並べる。
fn anchors(editor: &Editor) -> Vec<Point> {
    editor.document.leaves().map(|leaf| leaf.anchor()).collect()
}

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

/// ただ1つあるオブジェクトのパス。
fn only_path(editor: &Editor) -> BezPath {
    let objects: Vec<&Object> = editor.document.objects().collect();
    assert_eq!(objects.len(), 1, "{objects:?}");
    match &objects[0].shape {
        Shape::Path(path) => path.clone(),
        other => panic!("パスのはず: {other:?}"),
    }
}

fn close(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-6
}
