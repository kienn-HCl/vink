//! 図形に重ねる印: カーソル、選択の枠と軌跡、相対目盛り、ヒントのラベル、編集中の点。

use kurbo::{Affine, BezPath, Circle, Line, Point, Rect, Stroke};

use super::{Frame, Painter};
use crate::document::Style;
use crate::editor::Editor;
use crate::view::View;

/// カーソル十字の腕の長さ (論理px)。
const CURSOR_ARM: f64 = 9.0;
/// 相対目盛りの文字サイズ (論理px)。
const RULER_FONT_SIZE: f64 = 10.0;
/// 相対目盛りを何グリッドおきに置くか。
const RULER_STEP: u32 = 5;
/// 目印線の長さ (論理px、中心から片側)。
const RULER_TICK: f64 = 4.0;
/// 目印線と数値のあいだの隙間 (論理px)。
const RULER_GAP: f64 = 2.0;
/// ヒントラベルの文字サイズ (論理px)。
const HINT_FONT_SIZE: f64 = 11.0;
/// ヒントラベルの余白 (論理px)。
const HINT_PADDING: f64 = 2.0;
/// ヒントが指す点の印の半径 (論理px)。外側の輪と内側の芯。
const HINT_MARK_RADIUS: f64 = 3.0;
const HINT_MARK_CORE: f64 = 1.5;
/// 制御点の編集で、頂点と制御点に付ける印の大きさ (画面の px)。
const POINT_MARK_RADIUS: f64 = 4.0;

impl Painter {
    /// 制御点の編集 (§4.7)。編集中の形を確定後と同じスタイルで描き、その上に頂点 (四角) と
    /// 制御点 (丸) を、制御点から頂点への細い線で結んで重ねる。掴んでいる点は塗りで区別する。
    pub(super) fn draw_point_edit(
        &self,
        frame: &mut Frame,
        editor: &Editor,
        view: View,
        scale: f64,
    ) {
        let Some(edit) = editor.point_edit_view() else {
            return;
        };
        let transform = view.affine();
        self.stroke_shape(frame, transform, &edit.path, &edit.style);
        let color = self.theme.selection;
        let radius = POINT_MARK_RADIUS * scale;
        let thin = Stroke::new(scale);
        for (handle, vertex) in &edit.handles {
            let line = Line::new(view.to_screen(*vertex), view.to_screen(*handle));
            frame.stroke(&thin, Affine::IDENTITY, color, &line);
        }
        let ring = Stroke::new(1.5 * scale);
        for (handle, _) in &edit.handles {
            let circle = Circle::new(view.to_screen(*handle), radius);
            frame.fill(Affine::IDENTITY, self.theme.paper, &circle);
            frame.stroke(&ring, Affine::IDENTITY, color, &circle);
        }
        for vertex in &edit.vertices {
            let at = view.to_screen(*vertex);
            let square = Rect::from_center_size(at, (radius * 2.0, radius * 2.0));
            frame.fill(Affine::IDENTITY, self.theme.paper, &square);
            frame.stroke(&ring, Affine::IDENTITY, color, &square);
        }
        if let Some(grabbed) = edit.grabbed {
            let at = view.to_screen(grabbed);
            frame.fill(Affine::IDENTITY, color, &Circle::new(at, radius + scale));
        }
    }

    /// 選択オブジェクトのハイライト枠、`v` の軌跡、`<C-v>` の選択矩形 (§6, §4.3)。
    pub(super) fn draw_selection(&self, frame: &mut Frame, editor: &Editor, view: View) {
        let transform = view.affine();
        let stroke = Stroke::new(1.0 / view.scale().max(f64::EPSILON));

        // `v` で通ってきた線。通過ルールの「見えない線」を見えるようにするもの。
        let trail = editor.visual_trail();
        if trail.len() > 1 {
            let mut path = BezPath::new();
            path.move_to(trail[0]);
            for &point in &trail[1..] {
                path.line_to(point);
            }
            frame.stroke(
                &Stroke::new(Style::default().stroke_width),
                transform,
                self.theme.visual_trail,
                &path,
            );
        }
        for id in editor.selection() {
            // グループは中の葉すべてを囲む。
            let Some(bounds) = editor.document.bounding_box(*id) else {
                continue;
            };
            // 枠は図形に密着させず、線の太さぶん外へ広げて見分けやすくする。画面で見た
            // 外接矩形 (キャンバス座標) に掛ける。
            let bounds = bounds.inflate(4.0, 4.0);
            frame.stroke(&stroke, transform, self.theme.selection, &bounds);
        }
        if let Some(rect) = editor.visual_rect() {
            frame.stroke(&stroke, transform, self.theme.selection, &rect);
        }
    }

    /// カーソルの十字マーカー (§6)。
    pub(super) fn draw_cursor(&self, frame: &mut Frame, editor: &Editor, view: View, scale: f64) {
        let center = view.to_screen(editor.cursor());
        let arm = CURSOR_ARM * scale;
        let stroke = Stroke::new(2.0 * scale);
        for line in [
            Line::new((center.x - arm, center.y), (center.x + arm, center.y)),
            Line::new((center.x, center.y - arm), (center.x, center.y + arm)),
        ] {
            frame.stroke(&stroke, Affine::IDENTITY, self.theme.cursor, &line);
        }
    }

    /// カーソルからの相対目盛り (§6)。`:set ruler` で表示する。
    ///
    /// カーソルの行と列にだけ目盛りを置く。キャンバス全体に敷くと図形が読めなくなるが、
    /// 十字方向だけなら邪魔にならず、`15j` のようにカウントを打つのに足りる。
    /// vim の `relativenumber` と同じ役目を2次元でやるもの。
    ///
    /// 数値だけではどの線を指すのか分からないので、カーソルから伸びるガイド線と、
    /// 各目盛りに直交する目印線を添えて繋ぐ。
    pub(super) fn draw_relative_ruler(
        &self,
        frame: &mut Frame,
        editor: &Editor,
        view: View,
        scale: f64,
    ) {
        if !editor.relative_ruler {
            return;
        }
        let canvas = editor.document.canvas;
        let cursor = editor.cursor();
        let size = RULER_FONT_SIZE * scale;
        let tick = RULER_TICK * scale;
        let gap = RULER_GAP * scale;
        let stroke = Stroke::new(1.0);
        // 1px の線は半ピクセルずらすと縁がにじまない。
        let crisp = |v: f64| v.round() + 0.5;

        // カーソルから伸びる十字のガイド線。どの行・列の目盛りかを示す。
        let origin = view.to_screen(cursor);
        let near = view.to_screen(Point::ZERO);
        let far = view.to_screen(Point::new(canvas.width, canvas.height));
        for line in [
            Line::new((near.x, crisp(origin.y)), (far.x, crisp(origin.y))),
            Line::new((crisp(origin.x), near.y), (crisp(origin.x), far.y)),
        ] {
            frame.stroke(&stroke, Affine::IDENTITY, self.theme.ruler_guide, &line);
        }

        let mut steps = RULER_STEP;
        while f64::from(steps) * editor.grid <= canvas.width.max(canvas.height) {
            let offset = f64::from(steps) * editor.grid;
            let label = steps.to_string();
            let width = self.font.width(&label, size);
            // カーソルから四方へ同じ距離の点。キャンバス内のものだけ描く。
            for (at, horizontal) in [
                (Point::new(cursor.x - offset, cursor.y), true),
                (Point::new(cursor.x + offset, cursor.y), true),
                (Point::new(cursor.x, cursor.y - offset), false),
                (Point::new(cursor.x, cursor.y + offset), false),
            ] {
                if !(0.0..=canvas.width).contains(&at.x) || !(0.0..=canvas.height).contains(&at.y) {
                    continue;
                }
                let p = view.to_screen(at);
                // ガイド線に直交する目印。数値と位置をここで繋ぐ。
                let mark = if horizontal {
                    Line::new((crisp(p.x), p.y - tick), (crisp(p.x), p.y + tick))
                } else {
                    Line::new((p.x - tick, crisp(p.y)), (p.x + tick, crisp(p.y)))
                };
                frame.stroke(&stroke, Affine::IDENTITY, self.theme.ruler, &mark);

                // 数値は目印のすぐ外側。横の目盛りは上、縦の目盛りは右へ。
                let text_at = if horizontal {
                    Point::new(p.x - width / 2.0, p.y - tick - gap)
                } else {
                    Point::new(p.x + tick + gap, p.y + size / 3.0)
                };
                self.font
                    .draw(frame, &label, text_at, size, self.theme.ruler);
            }
            steps += RULER_STEP;
        }
    }

    /// ヒントのラベル (§6)。図形の上に重ねて描く。
    pub(super) fn draw_hints(&self, frame: &mut Frame, editor: &Editor, view: View, scale: f64) {
        let Some(hints) = editor.hints() else {
            return;
        };
        let size = HINT_FONT_SIZE * scale;
        let padding = HINT_PADDING * scale;
        let height = self.font.line_height(size) + padding * 2.0;
        for hint in hints.visible() {
            let at = view.to_screen(hint.at);
            let width = self.font.width(&hint.label, size);
            // ラベルは対象の右上に置く。対象そのものを隠さないため。
            let box_rect = Rect::new(
                at.x + padding,
                at.y - height + padding,
                at.x + width + padding * 3.0,
                at.y + padding,
            );
            frame.fill(Affine::IDENTITY, self.theme.hint_background, &box_rect);
            let baseline = self
                .font
                .centered_baseline(box_rect.y0, box_rect.height(), size);
            self.font.draw(
                frame,
                &hint.label,
                Point::new(box_rect.x0 + padding, baseline),
                size,
                self.theme.hint_foreground,
            );
        }
        // ラベルが指す点そのものに印を付ける。ラベルは点の右上にずらして置くので、
        // 角と辺の中点のように近い点が並ぶ `F` では、どのラベルがどの点か読めなくなる。
        // ラベルより後に描き、隣のラベルに隠されないようにする。
        for hint in hints.visible() {
            let at = view.to_screen(hint.at);
            frame.fill(
                Affine::IDENTITY,
                self.theme.hint_background,
                &Circle::new(at, HINT_MARK_RADIUS * scale),
            );
            frame.fill(
                Affine::IDENTITY,
                self.theme.hint_foreground,
                &Circle::new(at, HINT_MARK_CORE * scale),
            );
        }
    }
}
