//! キャンバス面の中身: 紙とグリッド、下敷き、図形、打っている途中の文字。

use kurbo::{Affine, Line, Point, Rect, Stroke};

use super::{Frame, Painter};
use crate::document::Shape;
use crate::editor::Editor;
use crate::view::View;

/// 何グリッドおきに強調線を入れるか。
const GRID_MAJOR_EVERY: u32 = 8;
/// グリッド線の間隔がこれ未満 (画面px) になったら細線を省く。
const GRID_MIN_SPACING: f64 = 3.0;
/// `:set focus` のあいだ、今のレイヤーのほかの図形を描く不透明度 (§4.4)。形は読めて、今のレイヤーと
/// 見分けがつく濃さ。
const FOCUS_DIM: f32 = 0.3;

impl Painter {
    /// キャンバス面とグリッド (§3.3, §6)。
    pub(super) fn draw_canvas(&self, frame: &mut Frame, editor: &Editor, view: View) {
        let top_left = view.to_screen(Point::ZERO);
        let canvas = editor.document.canvas;
        let bottom_right = view.to_screen(Point::new(canvas.width, canvas.height));
        let paper = Rect::from_points(top_left, bottom_right);
        frame.fill(Affine::IDENTITY, self.theme.paper, &paper);
        self.draw_background(frame, editor, view);

        let spacing = editor.grid * view.scale();
        if !editor.show_grid || spacing <= 0.0 {
            return;
        }
        let stroke = Stroke::new(1.0);
        // 1px の線は座標を半ピクセルずらすと縁がにじまない。
        let crisp = |v: f64| v.round() + 0.5;

        let mut draw_lines = |count: u32, vertical: bool| {
            for i in 0..=count {
                let major = i % GRID_MAJOR_EVERY == 0;
                if !major && spacing < GRID_MIN_SPACING {
                    continue;
                }
                let color = if major {
                    self.theme.grid_major
                } else {
                    self.theme.grid_minor
                };
                let offset = f64::from(i) * spacing;
                let line = if vertical {
                    let x = crisp(top_left.x + offset);
                    Line::new((x, paper.y0), (x, paper.y1))
                } else {
                    let y = crisp(top_left.y + offset);
                    Line::new((paper.x0, y), (paper.x1, y))
                };
                frame.stroke(&stroke, Affine::IDENTITY, color, &line);
            }
        };

        draw_lines((canvas.width / editor.grid).floor() as u32, true);
        draw_lines((canvas.height / editor.grid).floor() as u32, false);
    }

    /// トレース用の下敷き (§4.4 の `:background`、M12)。グリッドと図形より下に敷く。
    ///
    /// 上に描く線が読めるよう、紙の色を重ねて薄くする。重ねる濃さは `:set backgroundopacity=N`
    /// で決まり、既定の 0.5 なら不透明度 50% と同じ見た目。`:set backgroundvisible` で
    /// 隠しているあいだは描かない。
    pub(super) fn draw_background(&self, frame: &mut Frame, editor: &Editor, view: View) {
        if !editor.show_background {
            return;
        }
        let Some(image) = &editor.document.background else {
            return;
        };
        let opacity = editor.background_opacity.clamp(0.0, 1.0);
        if opacity <= 0.0 {
            return;
        }
        let transform = view.affine() * image.affine;
        frame.image(transform, image.data.pixmap());
        let wash = 1.0 - opacity;
        if wash > 0.0 {
            frame.fill(
                transform,
                self.theme.paper.with_alpha(wash),
                &image.pixel_rect(),
            );
        }
    }

    /// ドキュメントのオブジェクトと、作図中のパス (§3.1, §4.2)。
    ///
    /// 確定済みの頂点列は確定後と同じ見た目で、最後の頂点からカーソルまでの
    /// 未確定区間 (ラバーバンド) は薄い色で描く。打つ前の線との区別がつかないと、
    /// どこまでが確定したのか画面から読めない。
    pub(super) fn draw_objects(&self, frame: &mut Frame, editor: &Editor, view: View) {
        let transform = view.affine();
        // 木を辿り、祖先のグループの変換を重ねて描く。変形中の対象はプレビューの姿で
        // 返ってくる。ドキュメントは確定まで変わらない。
        // 既にある文字に打っているあいだは、その文字は打っている途中の姿で描く (draw_typing)。
        // `a` でパスを継ぎ足しているあいだも、そのパスは継ぎ足した姿で描く (作図中の確定済み)。
        let hidden = [
            editor.typing_target(),
            editor.extending_target(),
            editor.point_edit_target(),
        ];
        // `:set focus` のあいだは、今のレイヤーのほかを薄く描く (§4.4)。レイヤーは z順で
        // ひと続きに出てくるので、薄める区間の出入りでだけ層を積み直す。
        let active = editor.focus.then(|| editor.document.active_layer());
        let mut dimmed = false;
        for leaf in editor.visible_leaves() {
            let object = leaf.object;
            if hidden.contains(&Some(object.id)) {
                continue;
            }
            let dim = active.is_some_and(|active| leaf.layer() != Some(active));
            if dim != dimmed {
                if dim {
                    frame.push_opacity(FOCUS_DIM);
                } else {
                    frame.pop_layer();
                }
                dimmed = dim;
            }
            // グループの変換は剛体なので、線の太さは変わらない (§9)。
            let transform = if leaf.is_untransformed() {
                transform
            } else {
                transform * leaf.world()
            };
            // 矩形と楕円はパスへ均さずそのまま渡す。均すのは描画先で、そのときの倍率に合わせる。
            match &object.shape {
                Shape::Path(path) => self.stroke_shape(frame, transform, path, &object.style),
                Shape::Rect(rect) => {
                    self.stroke_shape(frame, transform * rect.affine(), &rect.rect, &object.style)
                }
                Shape::Ellipse(ellipse) => {
                    self.stroke_shape(frame, transform, ellipse, &object.style);
                }
                // 画像はスタイルを持たない。線も塗りも描かない (§9)。
                Shape::Image(image) => frame.image(transform * image.affine, image.data.pixmap()),
                // 文字は塗りの色で描く。線があれば字の輪郭にも引く (SVG と同じ)。
                Shape::Text(text) => {
                    let stroke = Stroke::new(object.style.stroke_width);
                    let transform = transform * text.affine;
                    for run in &text.layout().runs {
                        frame.text_run(
                            run,
                            transform,
                            object.style.fill,
                            object.style.stroke.map(|color| (&stroke, color)),
                        );
                    }
                }
            }
        }
        if dimmed {
            frame.pop_layer();
        }
        // 作図中の確定済みは、確定したときと同じスタイルで見せる。
        for (shape, style) in editor.drawing_pieces() {
            self.stroke_shape(frame, transform, &shape.to_path(), &style);
        }
        // うっすら出す候補。まだ確定していないので薄い色で描く。
        if let Some(shape) = editor.drawing_preview() {
            frame.stroke(
                &Stroke::new(editor.drawing_pen().stroke_width),
                transform,
                self.theme.draw_preview,
                &shape.to_path(),
            );
        }
        self.draw_selection(frame, editor, view);
    }

    /// 打っている途中の文字と、打つ位置の縦線、変換中の文字列の下線 (M13)。下線は字と同じ色。
    ///
    /// 文字はまだドキュメントに無いので、確定したときと同じスタイルでここで描く。縦線と下線は
    /// 画面の画素で太さを決める (拡大しても太らない)。
    pub(super) fn draw_typing(&self, frame: &mut Frame, editor: &Editor, view: View, scale: f64) {
        let Some(preview) = editor.typing_preview() else {
            return;
        };
        // 既にある文字に打っているなら、その文字のスタイルと置き場所 (グループの中なら
        // グループの変換も) のまま描く。
        let to_text = view.affine() * preview.world * preview.text.affine;
        let outline = Stroke::new(preview.style.stroke_width);
        for run in &preview.text.layout().runs {
            frame.text_run(
                run,
                to_text,
                preview.style.fill,
                preview.style.stroke.map(|color| (&outline, color)),
            );
        }
        let size = preview.text.size;
        let stroke = Stroke::new(2.0 * scale);
        let caret = preview.caret;
        let caret_line = Line::new(
            to_text * Point::new(caret.x, caret.y - size * 0.9),
            to_text * Point::new(caret.x, caret.y + size * 0.2),
        );
        frame.stroke(&stroke, Affine::IDENTITY, self.theme.cursor, &caret_line);
        if let Some((start, end, baseline)) = preview.preedit {
            let y = baseline + size * 0.12;
            let underline = Line::new(to_text * Point::new(start, y), to_text * Point::new(end, y));
            frame.stroke(
                &Stroke::new(scale.max(1.0)),
                Affine::IDENTITY,
                preview.style.fill.unwrap_or(self.theme.cursor),
                &underline,
            );
        }
    }
}
