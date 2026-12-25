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
    editor_from_svg(svg, 0.0, 0.0)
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
