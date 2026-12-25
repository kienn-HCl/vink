//! 画面表示 (仕様書 §6)。
//!
//! エディタの状態を [`Frame`] に描く。描画対象は
//! グリッド付きキャンバス、オブジェクト、カーソル、相対目盛り、ヒントラベル、
//! ステータスライン。

mod frame;
pub mod text;

use kurbo::{Affine, BezPath, Circle, Line, Point, Rect, Size, Stroke};
use peniko::Color;
use skrifa::raw::ReadError;

use crate::document::{Shape, Style};
use crate::editor::{DrawCommand, Editor};
use crate::mode::Mode;
use crate::view::View;
pub use frame::Frame;
use text::Font;

/// 埋め込みフォント。詳細と選定理由は [`text`] を参照。
pub const FONT_BYTES: &[u8] = include_bytes!("../../assets/DejaVuSansMono.ttf");

/// ステータスラインの高さ (論理px)。
const STATUS_HEIGHT: f64 = 22.0;
/// ステータスラインの文字サイズ (論理px)。
const STATUS_FONT_SIZE: f64 = 13.0;
/// ステータスラインの左右余白 (論理px)。
const STATUS_PADDING: f64 = 8.0;
/// カーソル十字の腕の長さ (論理px)。
const CURSOR_ARM: f64 = 9.0;
/// 何グリッドおきに強調線を入れるか。
const GRID_MAJOR_EVERY: u32 = 8;
/// グリッド線の間隔がこれ未満 (画面px) になったら細線を省く。
const GRID_MIN_SPACING: f64 = 3.0;
/// 相対目盛りの文字サイズ (論理px)。
const RULER_FONT_SIZE: f64 = 10.0;
/// 相対目盛りを何グリッドおきに置くか。
const RULER_STEP: u32 = 5;
/// 目印線の長さ (論理px、中心から片側)。
const RULER_TICK: f64 = 4.0;
/// 目印線と数値のあいだの隙間 (論理px)。
const RULER_GAP: f64 = 2.0;
/// `:set focus` のあいだ、今のレイヤーのほかの図形を描く不透明度 (§4.4)。形は読めて、今のレイヤーと
/// 見分けがつく濃さ。
const FOCUS_DIM: f32 = 0.3;
/// 補完候補1行ぶんの高さ (文字サイズに対する倍率)。
const COMPLETION_LINE_HEIGHT: f64 = 1.5;
/// 補完候補を一度に出す最大の行数。これを超えると窓をずらす。
const COMPLETION_MAX_ROWS: usize = 10;
/// ヒントラベルの文字サイズ (論理px)。
const HINT_FONT_SIZE: f64 = 11.0;
/// ヒントラベルの余白 (論理px)。
const HINT_PADDING: f64 = 2.0;
/// ヒントが指す点の印の半径 (論理px)。外側の輪と内側の芯。
const HINT_MARK_RADIUS: f64 = 3.0;
const HINT_MARK_CORE: f64 = 1.5;
/// 制御点の編集で、頂点と制御点に付ける印の大きさ (画面の px)。
const POINT_MARK_RADIUS: f64 = 4.0;
/// ポップアップの余白・枠線・題の文字サイズ・題と内容の隙間 (論理px)。
const POPUP_PADDING: f64 = 8.0;
const POPUP_BORDER: f64 = 1.0;
const POPUP_TITLE_SIZE: f64 = 13.0;
const POPUP_TITLE_GAP: f64 = 4.0;

pub struct Theme {
    /// キャンバスの外側。
    pub background: Color,
    /// キャンバス面。
    pub paper: Color,
    pub grid_minor: Color,
    pub grid_major: Color,
    pub cursor: Color,
    pub status_background: Color,
    pub status_foreground: Color,
    pub status_mode: Color,
    pub status_info: Color,
    pub status_error: Color,
    /// ドローモードのラバーバンド (未確定の線)。
    pub draw_preview: Color,
    /// 選択オブジェクトのハイライト枠 (§6)。
    pub selection: Color,
    /// ビジュアルモードでカーソルが通った軌跡 (§6)。
    pub visual_trail: Color,
    /// ヒントラベルの背景と文字 (§6)。
    pub hint_background: Color,
    pub hint_foreground: Color,
    /// カーソルからの相対目盛り (§6)。
    pub ruler: Color,
    /// 補完候補のポップアップ (§6)。
    pub completion_background: Color,
    pub completion_text: Color,
    pub completion_selected: Color,
    pub completion_selected_text: Color,
    /// 相対目盛りのガイド線。どの行・列の目盛りかを示す。
    pub ruler_guide: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: Color::from_rgb8(0x24, 0x24, 0x28),
            paper: Color::from_rgb8(0xff, 0xff, 0xff),
            grid_minor: Color::from_rgb8(0xe4, 0xe4, 0xea),
            grid_major: Color::from_rgb8(0xc4, 0xc4, 0xd0),
            cursor: Color::from_rgb8(0xe0, 0x48, 0x3c),
            status_background: Color::from_rgb8(0x2e, 0x2e, 0x34),
            status_foreground: Color::from_rgb8(0xc8, 0xc8, 0xd0),
            status_mode: Color::from_rgb8(0x7f, 0xc8, 0x6a),
            status_info: Color::from_rgb8(0x8a, 0xb8, 0xe0),
            status_error: Color::from_rgb8(0xe8, 0x7a, 0x70),
            draw_preview: Color::from_rgb8(0x9a, 0x9a, 0xb0),
            selection: Color::from_rgb8(0x3a, 0x86, 0xd8),
            // 選択枠と同系の淡い色。ドローモードのラバーバンド (灰) と区別する。
            visual_trail: Color::from_rgb8(0xa8, 0xc8, 0xec),
            // 図形と紛れないよう、目に付く色を当てる。
            hint_background: Color::from_rgb8(0xf5, 0xd0, 0x42),
            hint_foreground: Color::from_rgb8(0x20, 0x20, 0x24),
            // ステータスラインより一段明るくして、浮いているように見せる。
            completion_background: Color::from_rgb8(0x3a, 0x3a, 0x42),
            completion_text: Color::from_rgb8(0xc8, 0xc8, 0xd0),
            completion_selected: Color::from_rgb8(0x4a, 0x5a, 0x78),
            completion_selected_text: Color::from_rgb8(0xff, 0xff, 0xff),
            // 図形より目立たず、グリッド線よりは読める濃さ。
            ruler: Color::from_rgb8(0x70, 0x70, 0x88),
            ruler_guide: Color::from_rgb8(0xb8, 0xb8, 0xcc),
        }
    }
}

/// ステータスラインの高さ (物理px)。IME の候補窓をその位置に出すのに使う (M13)。
pub fn status_height(scale: f64) -> f64 {
    (STATUS_HEIGHT * scale).round()
}

/// キャンバスの描画に使える領域 (物理px)。ステータスラインを除いた分。
///
/// ビューの倍率と位置を決めるのに [`crate::editor::Editor`] 側も要るので、
/// ここから渡せるようにしてある。
pub fn canvas_area(window: Size, scale: f64) -> Size {
    let status = status_height(scale);
    Size::new(window.width, (window.height - status).max(0.0))
}

pub struct Painter {
    font: Font,
    theme: Theme,
}

impl Painter {
    pub fn new() -> Result<Self, ReadError> {
        Ok(Self {
            font: Font::from_bytes(FONT_BYTES)?.with_fallback(crate::text::BUNDLED_BYTES)?,
            theme: Theme::default(),
        })
    }

    /// エディタの現在状態を `frame` に積む。ピクセルに落とすのは [`Frame::render`]。
    ///
    /// `window` はウィンドウの物理サイズ、`scale` は DPI 倍率。
    pub fn draw(&self, frame: &mut Frame, editor: &Editor, window: Size, scale: f64) {
        frame.fill(Affine::IDENTITY, self.theme.background, &window.to_rect());

        let status_height = (STATUS_HEIGHT * scale).round();
        // 倍率と位置はエディタ側が持つ (§4.1 の `zz` `zi` `zo`)。
        let view = editor.view;

        self.draw_canvas(frame, editor, view);
        self.draw_objects(frame, editor, view);
        self.draw_point_edit(frame, editor, view, scale);
        // 文字を打っているあいだは十字のカーソルの代わりに打つ位置を出す。
        if editor.mode() == Mode::Text {
            self.draw_typing(frame, editor, view, scale);
        } else {
            self.draw_cursor(frame, editor, view, scale);
        }
        self.draw_relative_ruler(frame, editor, view, scale);
        self.draw_hints(frame, editor, view, scale);
        self.draw_popup(frame, editor, window, status_height, scale);
        self.draw_status_line(frame, editor, window, status_height, scale);
    }

    /// カーソルからの相対目盛り (§6)。`:set ruler` で表示する。
    ///
    /// カーソルの行と列にだけ目盛りを置く。キャンバス全体に敷くと図形が読めなくなるが、
    /// 十字方向だけなら邪魔にならず、`15j` のようにカウントを打つのに足りる。
    /// vim の `relativenumber` と同じ役目を2次元でやるもの。
    ///
    /// 数値だけではどの線を指すのか分からないので、カーソルから伸びるガイド線と、
    /// 各目盛りに直交する目印線を添えて繋ぐ。
    fn draw_relative_ruler(&self, frame: &mut Frame, editor: &Editor, view: View, scale: f64) {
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
    fn draw_hints(&self, frame: &mut Frame, editor: &Editor, view: View, scale: f64) {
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

    /// キャンバス面の中央に重ねるモーダルの窓 (§4.5、§6)。
    ///
    /// 枠線・背景・題の色は補完候補のポップアップと同じ系統。内容は描画コマンドの列を、
    /// 内容の左上を原点として論理px で写す。ステータスラインは隠さない。
    fn draw_popup(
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

    /// ドキュメントのオブジェクトと、作図中のパス (§3.1, §4.2)。
    ///
    /// 確定済みの頂点列は確定後と同じ見た目で、最後の頂点からカーソルまでの
    /// 未確定区間 (ラバーバンド) は薄い色で描く。打つ前の線との区別がつかないと、
    /// どこまでが確定したのか画面から読めない。
    fn draw_objects(&self, frame: &mut Frame, editor: &Editor, view: View) {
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

    /// 制御点の編集 (§4.7)。編集中の形を確定後と同じスタイルで描き、その上に頂点 (四角) と
    /// 制御点 (丸) を、制御点から頂点への細い線で結んで重ねる。掴んでいる点は塗りで区別する。
    fn draw_point_edit(&self, frame: &mut Frame, editor: &Editor, view: View, scale: f64) {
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
    fn draw_selection(&self, frame: &mut Frame, editor: &Editor, view: View) {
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

    fn stroke_shape(
        &self,
        frame: &mut Frame,
        transform: Affine,
        shape: &impl kurbo::Shape,
        style: &Style,
    ) {
        if let Some(fill) = style.fill {
            frame.fill(transform, fill, shape);
        }
        if let Some(stroke) = style.stroke {
            frame.stroke(&Stroke::new(style.stroke_width), transform, stroke, shape);
        }
    }

    /// コマンドラインの補完候補を、縦に並べたポップアップで出す (§6)。
    ///
    /// 補われる語の真上に置く。当たっている候補は背景を変えて示す。候補が多いときは
    /// 当たっているものが見えるように窓をずらす。
    fn draw_completion(&self, frame: &mut Frame, editor: &Editor, status_top: f64, scale: f64) {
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

    /// キャンバス面とグリッド (§3.3, §6)。
    fn draw_canvas(&self, frame: &mut Frame, editor: &Editor, view: View) {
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
    fn draw_background(&self, frame: &mut Frame, editor: &Editor, view: View) {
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

    /// カーソルの十字マーカー (§6)。
    /// 打っている途中の文字と、打つ位置の縦線、変換中の文字列の下線 (M13)。下線は字と同じ色。
    ///
    /// 文字はまだドキュメントに無いので、確定したときと同じスタイルでここで描く。縦線と下線は
    /// 画面の画素で太さを決める (拡大しても太らない)。
    fn draw_typing(&self, frame: &mut Frame, editor: &Editor, view: View, scale: f64) {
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

    fn draw_cursor(&self, frame: &mut Frame, editor: &Editor, view: View, scale: f64) {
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

    /// 最下部のステータスライン (§6)。
    ///
    /// 出しているのはモード (と変形・作図中の量)、カーソル座標、選択数、
    /// 入力中のキーシーケンス、マクロ録画の状態、そして直前のコマンドの結果。
    ///
    /// コマンドラインモードの間は、入力中の行だけを出す (vim と同じ)。
    fn draw_status_line(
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
}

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

#[cfg(test)]
mod snapshot;

#[cfg(test)]
mod tests {
    use super::*;

    /// 描いた結果のうち、紙の色 (白) のピクセルの割合。
    fn paper_ratio(painter: &Painter, editor: &Editor, window: Size) -> f64 {
        let (width, height) = (window.width as u16, window.height as u16);
        let mut frame = Frame::with_level(width, height, vello_cpu::Level::baseline());
        frame.begin(width, height);
        painter.draw(&mut frame, editor, window, 1.0);
        let pixmap = frame.render();
        let white = pixmap
            .data()
            .iter()
            .filter(|p| (p.r, p.g, p.b) == (0xff, 0xff, 0xff))
            .count();
        white as f64 / pixmap.data().len() as f64
    }

    #[test]
    fn ズーム中でも描画できる() {
        let painter = Painter::new().expect("フォント読み込み");
        let mut editor = Editor::default();
        let window = Size::new(900.0, 700.0);
        editor.set_view_area(canvas_area(window, 1.0), 1.0);
        for keys in [":set ruler<CR>", "8zi", "16zo"] {
            for key in crate::input::key::Key::parse_seq(keys).unwrap() {
                editor.feed_key(key);
            }
            assert!(
                paper_ratio(&painter, &editor, window) > 0.0,
                "{keys} のあとに紙が描かれていない"
            );
        }
    }

    #[test]
    fn 描画がパニックせず紙を描く() {
        let painter = Painter::new().expect("フォント読み込み");
        let editor = Editor::default();
        // 既定のキャンバス (800x600) はウィンドウの大半を占める。グリッド線のぶん白は減る。
        assert!(paper_ratio(&painter, &editor, Size::new(900.0, 700.0)) > 0.4);
    }

    #[test]
    fn コマンドラインでもメッセージを入力行のあとに出す() {
        let painter = Painter::new().expect("フォント読み込み");
        let mut editor = Editor::default();
        for key in crate::input::key::Key::parse_seq("i2l<Space><Esc>:w").unwrap() {
            editor.feed_key(key);
        }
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

    #[test]
    fn 極端に小さいウィンドウでも描画できる() {
        let painter = Painter::new().expect("フォント読み込み");
        let editor = Editor::default();
        paper_ratio(&painter, &editor, Size::new(1.0, 1.0));
    }
}

/// 1コマの描画時間を測る。`cargo test --release -- --ignored --nocapture 描画時間` で走らせる。
///
/// オブジェクト 1000 個 (パス・塗った矩形・楕円) を読み込み、細かいグリッドにして拡大した
/// 状態で、組み立て ([`Painter::draw`]) とピクセル化 ([`Frame::render`]) を合わせて測る。
#[cfg(test)]
mod bench {
    use std::fmt::Write as _;
    use std::time::Instant;

    use super::*;
    use crate::input::key::Key;

    /// 再現できるよう、乱数ではなく決まった式で散らす。
    fn document_svg(count: usize) -> String {
        let mut svg = String::from(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"800\" height=\"600\" viewBox=\"0 0 800 600\">\n",
        );
        for i in 0..count {
            let t = i as f64;
            let x = 20.0 + (t * 37.0) % 700.0;
            let y = 20.0 + (t * 53.0) % 500.0;
            let w = 10.0 + (t * 7.0) % 70.0;
            let h = 10.0 + (t * 11.0) % 70.0;
            match i % 3 {
                0 => writeln!(
                    svg,
                    "<path d=\"M{x} {y} L{} {} L{} {} L{} {}\" fill=\"none\" stroke=\"#000000\" stroke-width=\"2\"/>",
                    x + w,
                    y + h / 2.0,
                    x + w / 3.0,
                    y + h,
                    x - w / 2.0,
                    y + h / 3.0
                ),
                1 => writeln!(
                    svg,
                    "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"#88aaee\" stroke=\"#000000\" stroke-width=\"2\"/>"
                ),
                _ => writeln!(
                    svg,
                    "<ellipse cx=\"{x}\" cy=\"{y}\" rx=\"{}\" ry=\"{}\" fill=\"none\" stroke=\"#cc3333\" stroke-width=\"2\"/>",
                    w / 2.0,
                    h / 2.0
                ),
            }
            .unwrap();
        }
        svg.push_str("</svg>\n");
        svg
    }

    fn measure(label: &str, keys: &str, window: Size) {
        let path = std::env::temp_dir().join("vink-bench-1000.svg");
        std::fs::write(&path, document_svg(1000)).unwrap();
        let painter = Painter::new().unwrap();
        let mut editor = Editor::default();
        editor.set_view_area(canvas_area(window, 1.0), 1.0);
        let keys = format!(":e {}<CR>{keys}", path.display());
        for key in Key::parse_seq(&keys).unwrap() {
            editor.feed_key(key);
        }
        assert_eq!(editor.document.leaf_count(), 1000);

        let (width, height) = (window.width as u16, window.height as u16);
        let mut frame = Frame::new(width, height);
        let frames = 30;
        let (mut draw, mut render) = (0.0, 0.0);
        for _ in 0..frames {
            let t = Instant::now();
            frame.begin(width, height);
            painter.draw(&mut frame, &editor, window, 1.0);
            let t1 = Instant::now();
            frame.render();
            draw += (t1 - t).as_secs_f64();
            render += t1.elapsed().as_secs_f64();
        }
        let ms = |s: f64| s * 1000.0 / f64::from(frames);
        println!(
            "{label}: {:.2}ms/コマ (組み立て {:.2}ms + ピクセル化 {:.2}ms)",
            ms(draw + render),
            ms(draw),
            ms(render)
        );
    }

    #[test]
    #[ignore = "計測用。release で手で走らせる"]
    fn 描画時間() {
        let window = Size::new(900.0, 700.0);
        measure("等倍", "", window);
        measure("gridwidth=4, 3zi", ":set gridwidth=4<CR>3zi", window);
        measure(
            "gridwidth=4, 3zi, 相対目盛り",
            ":set gridwidth=4<CR>3zi:set ruler<CR>",
            window,
        );
        measure("等倍, 1920x1080", "", Size::new(1920.0, 1080.0));
        measure(
            "gridwidth=4, 3zi, 1920x1080",
            ":set gridwidth=4<CR>3zi",
            Size::new(1920.0, 1080.0),
        );
    }
}
