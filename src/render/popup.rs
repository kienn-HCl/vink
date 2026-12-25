//! ポップアップの窓 (§4.5、§6)。

use kurbo::{Affine, Line, Point, Rect, Size, Stroke};

use super::{Frame, Painter, STATUS_FONT_SIZE};
use crate::editor::{DrawCommand, Editor};

/// ポップアップの余白・枠線・題の文字サイズ・題と内容の隙間 (論理px)。
const POPUP_PADDING: f64 = 8.0;
const POPUP_BORDER: f64 = 1.0;
const POPUP_TITLE_SIZE: f64 = 13.0;
const POPUP_TITLE_GAP: f64 = 4.0;

impl Painter {
    /// キャンバス面の中央に重ねるモーダルの窓 (§4.5、§6)。
    ///
    /// 枠線・背景・題の色は補完候補のポップアップと同じ系統。内容は描画コマンドの列を、
    /// 内容の左上を原点として論理px で写す。ステータスラインは隠さない。
    pub(super) fn draw_popup(
        &self,
        frame: &mut Frame,
        editor: &Editor,
        window: Size,
        status_height: f64,
        scale: f64,
    ) {
        let Some(popup) = editor.popup() else {
            return;
        };
        let padding = POPUP_PADDING * scale;
        let title_size = POPUP_TITLE_SIZE * scale;
        let title_height = if popup.title.is_some() {
            self.font.line_height(title_size) + POPUP_TITLE_GAP * scale
        } else {
            0.0
        };
        let box_width = popup.width * scale + padding * 2.0;
        let box_height = popup.height * scale + padding * 2.0 + title_height;
        let canvas_height = (window.height - status_height).max(0.0);
        let left = (window.width - box_width) / 2.0;
        let top = (canvas_height - box_height) / 2.0;
        let box_rect = Rect::new(left, top, left + box_width, top + box_height);
        frame.fill(
            Affine::IDENTITY,
            self.theme.completion_background,
            &box_rect,
        );
        frame.stroke(
            &Stroke::new(POPUP_BORDER * scale),
            Affine::IDENTITY,
            self.theme.completion_selected,
            &box_rect,
        );
        if let Some(title) = &popup.title {
            let baseline = self.font.centered_baseline(
                top + padding,
                self.font.line_height(title_size),
                title_size,
            );
            self.font.draw(
                frame,
                title,
                Point::new(left + padding, baseline),
                title_size,
                self.theme.completion_text,
            );
        }
        let origin = Point::new(left + padding, top + padding + title_height);
        let transform = Affine::translate((origin.x, origin.y)) * Affine::scale(scale);
        for command in &popup.commands {
            match command {
                DrawCommand::Fill { x, y, w, h, color } => {
                    frame.fill(transform, *color, &Rect::new(*x, *y, x + w, y + h))
                }
                DrawCommand::Frame { x, y, w, h, color } => frame.stroke(
                    &Stroke::new(1.0),
                    transform,
                    *color,
                    &Rect::new(*x, *y, x + w, y + h),
                ),
                DrawCommand::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                    width,
                } => frame.stroke(
                    &Stroke::new(*width),
                    transform,
                    *color,
                    &Line::new((*x1, *y1), (*x2, *y2)),
                ),
                DrawCommand::Text { x, y, text, color } => self.font.draw(
                    frame,
                    text,
                    Point::new(origin.x + x * scale, origin.y + y * scale),
                    STATUS_FONT_SIZE * scale,
                    *color,
                ),
                DrawCommand::Swatch { x, y, w, h, color } => {
                    let rect = Rect::new(*x, *y, x + w, y + h);
                    frame.fill(transform, *color, &rect);
                    frame.stroke(
                        &Stroke::new(1.0),
                        transform,
                        self.theme.completion_text,
                        &rect,
                    );
                }
            }
        }
    }
}
