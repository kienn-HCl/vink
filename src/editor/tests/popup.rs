//! 色選択のポップアップ (§4.5)。

use super::*;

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
    feed(&mut editor, "i2l<Space><Esc>");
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
    feed(&mut editor, "i2l<Space><Esc>");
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
    feed(&mut editor, "i2l<Space><Esc>");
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
    feed(&mut editor, "i2l<Space><Esc>");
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
    feed(&mut editor, "i2l<Space><Esc>");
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
    feed(&mut editor, "i2l<Space><Esc>");
    feed(&mut editor, "20jv:fill<CR>");
    assert_eq!(error_text(&editor), "nothing selected");
    assert!(editor.popup().is_none());
    assert_eq!(editor.mode(), Mode::Visual);
}

#[test]
fn strokeの色選択は色だけを変え幅は保つ() {
    let mut editor = Editor::default();
    feed(&mut editor, "i2l<Space><Esc>");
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
