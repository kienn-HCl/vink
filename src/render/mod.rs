//! 画面表示 (仕様書 §6)。
//!
//! エディタの状態から vello の [`Scene`] を組み立てる。描画対象は
//! グリッド付きキャンバス、オブジェクト、カーソル、相対目盛り、ヒントラベル、
//! ステータスライン。

pub mod text;

use skrifa::raw::ReadError;
use vello::Scene;
use vello::kurbo::{Affine, BezPath, Line, Point, Rect, Size, Stroke};
use vello::peniko::{Color, Fill};

use crate::document::{Shape, Style};
use crate::editor::Editor;
use crate::mode::Mode;
use crate::view::View;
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
/// 補完候補1行ぶんの高さ (文字サイズに対する倍率)。
const COMPLETION_LINE_HEIGHT: f64 = 1.5;
/// 補完候補を一度に出す最大の行数。これを超えると窓をずらす。
const COMPLETION_MAX_ROWS: usize = 10;
/// ヒントラベルの文字サイズ (論理px)。
const HINT_FONT_SIZE: f64 = 11.0;
/// ヒントラベルの余白 (論理px)。
const HINT_PADDING: f64 = 2.0;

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

/// キャンバスの描画に使える領域 (物理px)。ステータスラインを除いた分。
///
/// ビューの倍率と位置を決めるのに [`crate::editor::Editor`] 側も要るので、
/// ここから渡せるようにしてある。
pub fn canvas_area(window: Size, scale: f64) -> Size {
    let status = (STATUS_HEIGHT * scale).round();
    Size::new(window.width, (window.height - status).max(0.0))
}

pub struct Painter {
    font: Font,
    theme: Theme,
}

impl Painter {
    pub fn new() -> Result<Self, ReadError> {
        Ok(Self {
            font: Font::from_bytes(FONT_BYTES)?,
            theme: Theme::default(),
        })
    }

    /// エディタの現在状態を `scene` に描く。
    ///
    /// `window` はウィンドウの物理サイズ、`scale` は DPI 倍率。
    pub fn draw(&self, scene: &mut Scene, editor: &Editor, window: Size, scale: f64) {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            self.theme.background,
            None,
            &window.to_rect(),
        );

        let status_height = (STATUS_HEIGHT * scale).round();
        // 倍率と位置はエディタ側が持つ (§4.1 の `zz` `zi` `zo`)。
        let view = editor.view;

        self.draw_canvas(scene, editor, view);
        self.draw_objects(scene, editor, view);
        self.draw_cursor(scene, editor, view, scale);
        self.draw_relative_ruler(scene, editor, view, scale);
        self.draw_hints(scene, editor, view, scale);
        self.draw_status_line(scene, editor, window, status_height, scale);
    }

    /// カーソルからの相対目盛り (§6)。`:set ruler` で表示する。
    ///
    /// カーソルの行と列にだけ目盛りを置く。キャンバス全体に敷くと図形が読めなくなるが、
    /// 十字方向だけなら邪魔にならず、`15j` のようにカウントを打つのに足りる。
    /// vim の `relativenumber` と同じ役目を2次元でやるもの。
    ///
    /// 数値だけではどの線を指すのか分からないので、カーソルから伸びるガイド線と、
    /// 各目盛りに直交する目印線を添えて繋ぐ。
    fn draw_relative_ruler(&self, scene: &mut Scene, editor: &Editor, view: View, scale: f64) {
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
            scene.stroke(
                &stroke,
                Affine::IDENTITY,
                self.theme.ruler_guide,
                None,
                &line,
            );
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
                scene.stroke(&stroke, Affine::IDENTITY, self.theme.ruler, None, &mark);

                // 数値は目印のすぐ外側。横の目盛りは上、縦の目盛りは右へ。
                let text_at = if horizontal {
                    Point::new(p.x - width / 2.0, p.y - tick - gap)
                } else {
                    Point::new(p.x + tick + gap, p.y + size / 3.0)
                };
                self.font
                    .draw(scene, &label, text_at, size, self.theme.ruler);
            }
            steps += RULER_STEP;
        }
    }

    /// ヒントのラベル (§6)。図形の上に重ねて描く。
    fn draw_hints(&self, scene: &mut Scene, editor: &Editor, view: View, scale: f64) {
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
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                self.theme.hint_background,
                None,
                &box_rect,
            );
            let baseline = self
                .font
                .centered_baseline(box_rect.y0, box_rect.height(), size);
            self.font.draw(
                scene,
                &hint.label,
                Point::new(box_rect.x0 + padding, baseline),
                size,
                self.theme.hint_foreground,
            );
        }
    }

    /// ドキュメントのオブジェクトと、作図中のパス (§3.1, §4.2)。
    ///
    /// 確定済みの頂点列は確定後と同じ見た目で、最後の頂点からカーソルまでの
    /// 未確定区間 (ラバーバンド) は薄い色で描く。打つ前の線との区別がつかないと、
    /// どこまでが確定したのか画面から読めない。
    fn draw_objects(&self, scene: &mut Scene, editor: &Editor, view: View) {
        let transform = view.affine();
        for layer in editor.document.layers() {
            for object in &layer.objects {
                // 矩形と楕円はパスへ均さずそのまま渡す。vello が直接扱える。
                match &object.shape {
                    Shape::Path(path) => self.stroke_shape(scene, transform, path, &object.style),
                    Shape::Rect(rect) => self.stroke_shape(
                        scene,
                        transform * rect.affine(),
                        &rect.rect,
                        &object.style,
                    ),
                    Shape::Ellipse(ellipse) => {
                        self.stroke_shape(scene, transform, ellipse, &object.style);
                    }
                }
            }
        }
        // 作図中の確定済みは、確定したときと同じスタイルで見せる。
        for shape in editor.drawing_shapes() {
            self.stroke_shape(scene, transform, &shape.to_path(), &editor.default_style);
        }
        // うっすら出す候補。まだ確定していないので薄い色で描く。
        if let Some(shape) = editor.drawing_preview() {
            scene.stroke(
                &Stroke::new(editor.default_style.stroke_width),
                transform,
                self.theme.draw_preview,
                None,
                &shape.to_path(),
            );
        }
        self.draw_selection(scene, editor, view);
    }

    /// 選択オブジェクトのハイライト枠、`v` の軌跡、`<C-v>` の選択矩形 (§6, §4.3)。
    fn draw_selection(&self, scene: &mut Scene, editor: &Editor, view: View) {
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
            scene.stroke(
                &Stroke::new(Style::default().stroke_width),
                transform,
                self.theme.visual_trail,
                None,
                &path,
            );
        }
        for id in editor.selection() {
            let Some(object) = editor.document.object_by_id(*id) else {
                continue;
            };
            // 枠は図形に密着させず、線の太さぶん外へ広げて見分けやすくする。
            let bounds = object.bounding_box().inflate(4.0, 4.0);
            scene.stroke(&stroke, transform, self.theme.selection, None, &bounds);
        }
        if let Some(rect) = editor.visual_rect() {
            scene.stroke(&stroke, transform, self.theme.selection, None, &rect);
        }
    }

    fn stroke_shape(
        &self,
        scene: &mut Scene,
        transform: Affine,
        shape: &impl vello::kurbo::Shape,
        style: &Style,
    ) {
        if let Some(fill) = style.fill {
            scene.fill(Fill::NonZero, transform, fill, None, shape);
        }
        scene.stroke(
            &Stroke::new(style.stroke_width),
            transform,
            style.stroke,
            None,
            shape,
        );
    }

    /// コマンドラインの補完候補を、縦に並べたポップアップで出す (§6)。
    ///
    /// 補われる語の真上に置く。当たっている候補は背景を変えて示す。候補が多いときは
    /// 当たっているものが見えるように窓をずらす。
    fn draw_completion(&self, scene: &mut Scene, editor: &Editor, status_top: f64, scale: f64) {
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
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            self.theme.completion_background,
            None,
            &box_rect,
        );

        for (i, candidate) in shown.iter().enumerate() {
            let top = box_rect.y0 + row * i as f64;
            let selected = at == Some(first + i);
            if selected {
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    self.theme.completion_selected,
                    None,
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
                scene,
                candidate,
                Point::new(box_rect.x0 + padding, baseline),
                size,
                color,
            );
        }
    }

    /// キャンバス面とグリッド (§3.3, §6)。
    fn draw_canvas(&self, scene: &mut Scene, editor: &Editor, view: View) {
        let top_left = view.to_screen(Point::ZERO);
        let canvas = editor.document.canvas;
        let bottom_right = view.to_screen(Point::new(canvas.width, canvas.height));
        let paper = Rect::from_points(top_left, bottom_right);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            self.theme.paper,
            None,
            &paper,
        );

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
                scene.stroke(&stroke, Affine::IDENTITY, color, None, &line);
            }
        };

        draw_lines((canvas.width / editor.grid).floor() as u32, true);
        draw_lines((canvas.height / editor.grid).floor() as u32, false);
    }

    /// カーソルの十字マーカー (§6)。
    fn draw_cursor(&self, scene: &mut Scene, editor: &Editor, view: View, scale: f64) {
        let center = view.to_screen(editor.cursor());
        let arm = CURSOR_ARM * scale;
        let stroke = Stroke::new(2.0 * scale);
        for line in [
            Line::new((center.x - arm, center.y), (center.x + arm, center.y)),
            Line::new((center.x, center.y - arm), (center.x, center.y + arm)),
        ] {
            scene.stroke(&stroke, Affine::IDENTITY, self.theme.cursor, None, &line);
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
        scene: &mut Scene,
        editor: &Editor,
        window: Size,
        height: f64,
        scale: f64,
    ) {
        let top = window.height - height;
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            self.theme.status_background,
            None,
            &Rect::new(0.0, top, window.width, window.height),
        );

        let size = STATUS_FONT_SIZE * scale;
        let baseline = self.font.centered_baseline(top, height, size);
        if editor.mode == Mode::Command {
            // 末尾の `_` は入力位置。カーソル点滅は持っていない。
            self.font.draw(
                scene,
                &format!(":{}_", editor.command_line()),
                Point::new(STATUS_PADDING * scale, baseline),
                size,
                self.theme.status_foreground,
            );
            self.draw_completion(scene, editor, top, scale);
            return;
        }

        let mut x = STATUS_PADDING * scale;
        let mut put = |text: &str, color: Color| {
            self.font
                .draw(scene, text, Point::new(x, baseline), size, color);
            x += self.font.width(text, size);
        };

        put(editor.mode.label(), self.theme.status_mode);
        // 変形中は、いまの量をモードの隣に出す。
        if let Some(label) = editor.transform_label() {
            put(&format!(" {label}"), self.theme.status_mode);
        }
        // 図形の作図中は、種類と今の大きさを同じ位置に出す。
        if let Some(label) = editor.draw_label() {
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
        // 選択数は選んでいるときだけ出す (§6)。
        let selected = editor.selection().len();
        if selected > 0 {
            put(&format!(" | {selected} sel"), self.theme.status_foreground);
        }
        put(
            &format!(" | {}", editor.parser.pending_display()),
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
mod tests {
    use super::*;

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
            let mut scene = Scene::new();
            painter.draw(&mut scene, &editor, window, 1.0);
            assert!(
                scene.encoding().n_paths > 0,
                "{keys} でパスが積まれていない"
            );
        }
    }

    #[test]
    fn 描画がパニックせずシーンを埋める() {
        let painter = Painter::new().expect("フォント読み込み");
        let editor = Editor::default();
        let mut scene = Scene::new();
        painter.draw(&mut scene, &editor, Size::new(900.0, 700.0), 1.0);
        assert!(scene.encoding().n_paths > 0, "パスが1つも積まれていない");
    }

    #[test]
    fn 極端に小さいウィンドウでも描画できる() {
        let painter = Painter::new().expect("フォント読み込み");
        let editor = Editor::default();
        let mut scene = Scene::new();
        painter.draw(&mut scene, &editor, Size::new(1.0, 1.0), 1.0);
    }
}
