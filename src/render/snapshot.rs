//! 描画のスナップショットテスト。
//!
//! エディタにキーを流し、[`Frame`] に描いたピクセルを `tests/snapshots/` の期待画像と比べる。
//! CPU で描くので GPU もウィンドウも要らず、CI でもそのまま走る。
//!
//! 見た目を意図して変えたときは、期待画像を描き直す:
//!
//! ```sh
//! VINK_UPDATE_SNAPSHOTS=1 cargo test snapshot
//! ```
//!
//! 食い違ったときは、実際に描いたものを `target/snapshots/<名前>.png` に残す。
//!
//! SIMD の段はアーキテクチャの最低線 ([`Level::baseline`]、x86-64 なら SSE2) に固定する。
//! 実行時に選ばせると、AVX2 の有無 (FMA で丸めが変わる) で縁の濃淡が変わりうるため。
//! それでも三角関数などは OS の数学ライブラリに依り、縁の濃淡が 1 段ずれることはありうる。
//! そこで完全一致ではなく、ずれの大きいピクセルの数で判定する。

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use kurbo::Size;
use vello_cpu::{Level, Pixmap};

use super::{Frame, Painter, canvas_area};
use crate::editor::Editor;
use crate::input::key::Key;

/// ウィンドウの大きさ。アプリの初期ウィンドウと同じ。
const WINDOW: Size = Size::new(900.0, 700.0);
/// この値以下の色の差は、ずれとして数えない。
const CHANNEL_TOLERANCE: u8 = 3;
/// ずれの大きいピクセルがこれを超えたら落とす。カーソル1つ (約 70px) が消えれば落ちる大きさ。
const MAX_DIFFERING_PIXELS: usize = 16;

fn render(keys: &str) -> Pixmap {
    render_from(Editor::default(), keys)
}

/// 用意したエディタにキーを流して描く。
fn render_from(mut editor: Editor, keys: &str) -> Pixmap {
    let painter = Painter::new().expect("フォント読み込み");
    editor.set_view_area(canvas_area(WINDOW, 1.0), 1.0);
    for key in Key::parse_seq(keys).expect("キー列の記法") {
        editor.feed_key(key);
    }
    let (width, height) = (WINDOW.width as u16, WINDOW.height as u16);
    let mut frame = Frame::with_level(width, height, Level::baseline());
    frame.begin(width, height);
    painter.draw(&mut frame, &editor, WINDOW, 1.0);
    frame.render().clone()
}

fn assert_snapshot(name: &str, keys: &str) {
    assert_rendered(name, render(keys));
}

fn assert_rendered(name: &str, actual: Pixmap) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let expected_path = root.join("tests/snapshots").join(format!("{name}.png"));

    if std::env::var_os("VINK_UPDATE_SNAPSHOTS").is_some() {
        fs::create_dir_all(expected_path.parent().unwrap()).unwrap();
        fs::write(&expected_path, actual.into_png().unwrap()).unwrap();
        return;
    }

    let expected = fs::read(&expected_path).unwrap_or_else(|_| {
        panic!(
            "{} が無い。VINK_UPDATE_SNAPSHOTS=1 で作る",
            expected_path.display()
        )
    });
    let expected = Pixmap::from_png(Cursor::new(expected)).expect("期待画像を読めない");

    let same_size = (expected.width(), expected.height()) == (actual.width(), actual.height());
    let differing = if same_size {
        expected
            .data()
            .iter()
            .zip(actual.data())
            .filter(|(e, a)| {
                [(e.r, a.r), (e.g, a.g), (e.b, a.b), (e.a, a.a)]
                    .iter()
                    .any(|(e, a)| e.abs_diff(*a) > CHANNEL_TOLERANCE)
            })
            .count()
    } else {
        usize::MAX
    };

    if differing > MAX_DIFFERING_PIXELS {
        let out = root.join("target/snapshots").join(format!("{name}.png"));
        fs::create_dir_all(out.parent().unwrap()).unwrap();
        fs::write(&out, actual.into_png().unwrap()).unwrap();
        panic!(
            "{name}: 期待画像と{}食い違う。実際の絵は {}",
            if same_size {
                format!(" {differing} ピクセル")
            } else {
                "大きさが".to_string()
            },
            out.display()
        );
    }
}

/// 線・矩形・楕円を描いて塗り、相対目盛りを出す。図形、塗り、グリッド、カーソル、
/// 目盛りの数字、ステータスラインの文字がひととおり入る。
#[test]
fn 描いて塗って目盛りを出す() {
    assert_snapshot(
        "draw",
        "i6l<Space>R5l3j<Space>E4l4j<Space><Esc>:fill #88aaee<CR>zr",
    );
}

/// 拡大した状態でコマンドラインの補完候補を出す。倍率の効いたグリッドと線、
/// 補完のポップアップ、コマンドラインの文字が入る。
#[test]
fn 拡大して補完候補を出す() {
    assert_snapshot("zoom_complete", "i6l3j<Space><Esc>2zi:set <Tab>");
}

/// 文字 (M13)。日本語と英字が同梱のフォントで並び、回した文字は向きごと回る。
/// ステータスラインにも日本語が出る (コマンドラインに打ちかけ)。
#[test]
fn 文字を描く() {
    assert_snapshot(
        "text",
        ":set fontsize=40<CR>:text vink 日本語<CR>6j:text 回す<CR>r30l<CR>:text あ",
    );
}

/// キャンバスの上で打っている途中 (M13)。2行目の途中に打つ位置の縦線、変換中の字に下線が出る。
/// 十字のカーソルは出さない。ステータスラインは TEXT。
#[test]
fn 打っている途中の文字を描く() {
    let mut editor = Editor::default();
    editor.set_view_area(canvas_area(WINDOW, 1.0), 1.0);
    for key in Key::parse_seq(":set fontsize=40<CR>tvink<CR>日本<Left>").expect("キー列の記法")
    {
        editor.feed_key(key);
    }
    editor.set_preedit("ご");
    assert_rendered("typing", render_from(editor, ""));
}

/// 矩形の注目点にヒントを出す (`F`)。ラベルと、指す点の印が入る。
#[test]
fn 注目点のヒントを出す() {
    assert_snapshot("point_hints", "iR8l5j<Space><Esc>F");
}

/// 回したグループの中の矩形・楕円・線 (M11)。祖先の変換を重ねて描き、選択の枠は
/// 画面で見た外接矩形に掛かる。
#[test]
#[allow(
    clippy::field_reassign_with_default,
    reason = "Editor のほかのフィールドは非公開で、初期化子には書けない"
)]
fn 回したグループの中を描く() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
      <g id="layer0">
        <path d="M320,240 L480,240" stroke="#000000" stroke-width="2"/>
        <g transform="translate(400 304) rotate(30)">
          <rect x="0" y="0" width="64" height="32" fill="#88aaee" stroke="#000000" stroke-width="2"/>
          <g transform="rotate(-60)">
            <ellipse cx="80" cy="0" rx="24" ry="12" fill="none" stroke="#cc3333" stroke-width="3"/>
          </g>
        </g>
      </g>
    </svg>"##;
    let mut editor = Editor::default();
    editor.document = crate::svg::from_svg(svg).expect("読める");
    // カーソル (400, 304) は矩形の角。`v` でそれを選ぶ。
    assert_rendered("group", render_from(editor, "v"));
}

/// 回して拡大した画像の上に線を引く (M12)。画素の並びと向き、上に重なる線、
/// 選択の枠が入る。画像は左上の1画素だけが赤で、残りは青。
#[test]
#[allow(
    clippy::field_reassign_with_default,
    reason = "Editor のほかのフィールドは非公開で、初期化子には書けない"
)]
fn 回した画像の上に描く() {
    let png = crate::image::ImageData::decode(crate::image::tests::png(4, 3)).expect("読める");
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
          <g id="layer0">
            <image transform="translate(400 300) rotate(20)" width="128" height="96" href="{}"/>
            <path d="M320,380 L560,380" stroke="#000000" stroke-width="3"/>
          </g>
        </svg>"##,
        png.to_data_uri()
    );
    let mut editor = Editor::default();
    editor.document = crate::svg::from_svg(&svg).expect("読める");
    // カーソルは最初キャンバスの中央 (400, 300)。画像の左上の角に当たるので `v` で選べる。
    assert_rendered("image", render_from(editor, "v"));
}

/// トレース用の下敷き (M12) の上に線を引く。下敷きは紙の色で半分に薄まり、グリッドと線は
/// その上に出る。左上の赤い画素で向きが分かる。
#[test]
#[allow(
    clippy::field_reassign_with_default,
    reason = "Editor のほかのフィールドは非公開で、初期化子には書けない"
)]
fn 下敷きの上に描く() {
    assert_rendered("background", render_from(background_editor(), ""));
}

/// 下敷きと線を置いたエディタ。スナップショットの共通の下ごしらえ。
#[allow(
    clippy::field_reassign_with_default,
    reason = "Editor のほかのフィールドは非公開で、初期化子には書けない"
)]
fn background_editor() -> Editor {
    let png = crate::image::ImageData::decode(crate::image::tests::png(4, 3)).expect("読める");
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600">
          <image data-vink="background" opacity="0.5" width="800" height="600" href="{}"/>
          <g id="layer0">
            <path d="M120,420 L680,180" stroke="#000000" stroke-width="3"/>
          </g>
        </svg>"##,
        png.to_data_uri()
    );
    let mut editor = Editor::default();
    editor.document = crate::svg::from_svg(&svg).expect("読める");
    assert!(editor.document.background.is_some());
    editor
}

/// `:set backgroundopacity=1` で下敷きが薄まらず元の色のまま出る。
#[test]
fn 下敷きを薄めずに描く() {
    assert_rendered(
        "background_opacity",
        render_from(background_editor(), ":set backgroundopacity=1<CR>"),
    );
}

/// `:set backgroundvisible!` で下敷きを隠す。グリッドと線はそのまま残る。
#[test]
fn 下敷きを隠して描く() {
    assert_rendered(
        "background_hidden",
        render_from(background_editor(), ":set backgroundvisible!<CR>"),
    );
}

/// `:set focus` (§4.4)。今のレイヤー (上) の外の塗った矩形と線を薄く描く。
/// 塗りと輪郭が重なるところも一様に薄まる。今のレイヤーの楕円はそのままの濃さ。
#[test]
fn 今のレイヤーのほかを薄く描く() {
    assert_snapshot(
        "focus",
        "iR8l5j<Space><Esc>:fill #88aaee<CR>i8l5j<Space><Esc>o3lE8l5j<Space><Esc>:fill #cc3333<CR>:set focus<CR>",
    );
}

/// 色選択のポップアップ。既定の32色を 8×4 に並べ、選んでいる色を枠で示す。
/// 題には選んでいる色の `#rrggbb` が出る。
#[test]
fn 色選択を開く() {
    assert_snapshot("color_picker", "i6l<Space><Esc>:fill<CR>llllljj");
}
