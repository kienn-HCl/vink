//! ステータスラインと、コマンドラインの補完候補 (§6)。

use kurbo::{Affine, Point, Rect, Size};
use peniko::Color;

use super::{Frame, Painter, STATUS_FONT_SIZE, STATUS_PADDING};
use crate::editor::Editor;
use crate::mode::Mode;

/// 補完候補1行ぶんの高さ (文字サイズに対する倍率)。
const COMPLETION_LINE_HEIGHT: f64 = 1.5;
/// 補完候補を一度に出す最大の行数。これを超えると窓をずらす。
const COMPLETION_MAX_ROWS: usize = 10;

/// ステータスラインに出す倍率 (§6)。等倍のときは出さない。
///
/// 1押し 1.25 倍なので、整数%では 1 段ぶんの差が潰れる領域がある (0.1 倍付近)。
/// 小さいうちだけ小数を1桁足す。
fn zoom_label(zoom: f64) -> Option<String> {
    if (zoom - 1.0).abs() < 1e-9 {
        return None;
    }
    let percent = zoom * 100.0;
    Some(if percent < 100.0 {
        format!("{percent:.1}%")
    } else {
        format!("{}%", percent.round() as i64)
    })
}

impl Painter {
    /// 最下部のステータスライン (§6)。
    ///
    /// 出しているのはモード (と変形・作図中の量)、カーソル座標、選択数、
    /// 入力中のキーシーケンス、マクロ録画の状態、そして直前のコマンドの結果。
    ///
    /// コマンドラインモードの間は、入力中の行だけを出す (vim と同じ)。
    pub(super) fn draw_status_line(
        &self,
        frame: &mut Frame,
        editor: &Editor,
        window: Size,
        height: f64,
        scale: f64,
    ) {
        let top = window.height - height;
        frame.fill(
            Affine::IDENTITY,
            self.theme.status_background,
            &Rect::new(0.0, top, window.width, window.height),
        );

        let size = STATUS_FONT_SIZE * scale;
        let baseline = self.font.centered_baseline(top, height, size);
        if editor.mode() == Mode::Command {
            // 末尾の `_` は入力位置。カーソル点滅は持っていない。IME の変換中の文字列は
            // 入力位置の手前に下線を引いて出す (M13)。
            let typed = format!(":{}", editor.command_line());
            let left = STATUS_PADDING * scale;
            self.font.draw(
                frame,
                &typed,
                Point::new(left, baseline),
                size,
                self.theme.status_foreground,
            );
            let mut x = left + self.font.width(&typed, size);
            let preedit = editor.command_preedit();
            if !preedit.is_empty() {
                let width = self.font.width(preedit, size);
                self.font.draw(
                    frame,
                    preedit,
                    Point::new(x, baseline),
                    size,
                    self.theme.status_info,
                );
                let underline = (baseline + 2.0 * scale).round();
                frame.fill(
                    Affine::IDENTITY,
                    self.theme.status_info,
                    &Rect::new(x, underline, x + width, underline + scale.max(1.0)),
                );
                x += width;
            }
            self.font.draw(
                frame,
                "_",
                Point::new(x, baseline),
                size,
                self.theme.status_foreground,
            );
            x += self.font.width("_", size);
            // コマンドラインのあいだも、閉じる操作を止めたエラーなどは入力行のあとに出す (§6)。
            if let Some(message) = editor.message() {
                let color = if message.is_error {
                    self.theme.status_error
                } else {
                    self.theme.status_info
                };
                self.font.draw(
                    frame,
                    &format!("  {}", message.text),
                    Point::new(x, baseline),
                    size,
                    color,
                );
            }
            self.draw_completion(frame, editor, top, scale);
            return;
        }

        let mut x = STATUS_PADDING * scale;
        let mut put = |text: &str, color: Color| {
            self.font
                .draw(frame, text, Point::new(x, baseline), size, color);
            x += self.font.width(text, size);
        };

        put(editor.mode().label(), self.theme.status_mode);
        // 変形中は、いまの量をモードの隣に出す。
        if let Some(label) = editor.transform_label() {
            put(&format!(" {label}"), self.theme.status_mode);
        }
        // 図形の作図中は、種類と今の大きさを同じ位置に出す。
        if let Some(label) = editor.draw_label() {
            put(&format!(" {label}"), self.theme.status_mode);
        }
        // 制御点を掴んでいるあいだは、反対側を揃えるかどうか。
        if let Some(label) = editor.point_edit_label() {
            put(&format!(" {label}"), self.theme.status_mode);
        }

        let cursor = editor.cursor();
        put(
            &format!(
                " | ({}, {})",
                cursor.x.round() as i64,
                cursor.y.round() as i64
            ),
            self.theme.status_foreground,
        );
        // 倍率は等倍でないときだけ出す (§6)。
        if let Some(zoom) = zoom_label(editor.view.zoom()) {
            put(&format!(" | {zoom}"), self.theme.status_info);
        }
        // レイヤーが2枚以上あれば、描いたものが入る今のレイヤーを出す (§6)。
        if let Some(layer) = editor.layer_label() {
            put(&format!(" | {layer}"), self.theme.status_foreground);
        }
        // カーソル直下の図形がグループの中にあれば、何段の中かを出す (§6)。`ag` が効く手がかり。
        match editor.group_depth_at_cursor() {
            0 => {}
            1 => put(" | group", self.theme.status_foreground),
            depth => put(&format!(" | group {depth}"), self.theme.status_foreground),
        }
        // 選択数は選んでいるときだけ出す (§6)。
        let selected = editor.selection().len();
        if selected > 0 {
            put(&format!(" | {selected} sel"), self.theme.status_foreground);
        }
        put(
            &format!(" | {}", editor.pending_display()),
            self.theme.status_foreground,
        );

        // マクロ録画中の表示 (§6)。
        if let Some(register) = editor.recording_register() {
            put(&format!(" | rec @{register}"), self.theme.status_error);
        }

        if let Some(message) = editor.message() {
            let color = if message.is_error {
                self.theme.status_error
            } else {
                self.theme.status_info
            };
            put(&format!("  {}", message.text), color);
        }
    }

    /// コマンドラインの補完候補を、縦に並べたポップアップで出す (§6)。
    ///
    /// 補われる語の真上に置く。当たっている候補は背景を変えて示す。候補が多いときは
    /// 当たっているものが見えるように窓をずらす。
    pub(super) fn draw_completion(
        &self,
        frame: &mut Frame,
        editor: &Editor,
        status_top: f64,
        scale: f64,
    ) {
        let Some((candidates, at)) = editor.command_candidates() else {
            return;
        };
        if candidates.is_empty() {
            return;
        }
        let size = STATUS_FONT_SIZE * scale;
        let row = (size * COMPLETION_LINE_HEIGHT).round();
        let padding = STATUS_PADDING * scale;

        // 当たっているものが窓に入るようにずらす。
        let visible = candidates.len().min(COMPLETION_MAX_ROWS);
        let first = at
            .map_or(0, |at| at.saturating_sub(visible - 1))
            .min(candidates.len().saturating_sub(visible));
        let shown = &candidates[first..first + visible];

        let text_width = shown
            .iter()
            .map(|c| self.font.width(c, size))
            .fold(0.0, f64::max);
        // 補われる語の真上に出す。`:` と、置き換えない部分のぶんだけ右へ寄る。
        let left = padding
            + self
                .font
                .width(&format!(":{}", editor.command_completion_prefix()), size);
        let height = row * visible as f64;
        let box_rect = Rect::new(
            left,
            status_top - height,
            left + text_width + padding * 2.0,
            status_top,
        );
        frame.fill(
            Affine::IDENTITY,
            self.theme.completion_background,
            &box_rect,
        );

        for (i, candidate) in shown.iter().enumerate() {
            let top = box_rect.y0 + row * i as f64;
            let selected = at == Some(first + i);
            if selected {
                frame.fill(
                    Affine::IDENTITY,
                    self.theme.completion_selected,
                    &Rect::new(box_rect.x0, top, box_rect.x1, top + row),
                );
            }
            let color = if selected {
                self.theme.completion_selected_text
            } else {
                self.theme.completion_text
            };
            let baseline = self.font.centered_baseline(top, row, size);
            self.font.draw(
                frame,
                candidate,
                Point::new(box_rect.x0 + padding, baseline),
                size,
                color,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::status_height;

    #[test]
    fn コマンドラインでもメッセージを入力行のあとに出す() {
        let painter = Painter::new().expect("フォント読み込み");
        let mut editor = Editor::default();
        crate::test_support::feed(&mut editor, "i2l<Space><Esc>:w");
        assert_eq!(editor.mode(), crate::mode::Mode::Command);
        assert!(editor.message().is_none());

        let window = Size::new(900.0, 700.0);
        let height = status_height(1.0);
        let (width, tall) = (window.width as u16, window.height as u16);
        let render = |editor: &Editor| {
            let mut frame = Frame::with_level(width, tall, vello_cpu::Level::baseline());
            frame.begin(width, tall);
            painter.draw_status_line(&mut frame, editor, window, height, 1.0);
            frame.render().clone()
        };
        let before = render(&editor);
        assert!(!editor.request_close());
        let after = render(&editor);

        let input = format!(":{}_", editor.command_line());
        let after_input = STATUS_PADDING + painter.font.width(&input, STATUS_FONT_SIZE) - 1.0;
        let top = (window.height - height) as usize;
        let mut changed = 0;
        for y in 0..usize::from(tall) {
            for x in 0..usize::from(width) {
                let index = y * usize::from(width) + x;
                let (a, b) = (before.data()[index], after.data()[index]);
                if (a.r, a.g, a.b, a.a) == (b.r, b.g, b.b, b.a) {
                    continue;
                }
                changed += 1;
                assert!(
                    y >= top && x as f64 >= after_input,
                    "入力行のあと以外に差分: ({x}, {y})"
                );
            }
        }
        assert!(changed > 0, "メッセージが描かれていない");
    }
}
