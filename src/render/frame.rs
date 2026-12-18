//! 1コマぶんの描画先。vello_cpu の描画コンテキストと、描き上がったピクセルを持つ。
//!
//! [`super::Painter`] はここに図形と文字を積み、[`Frame::render`] でピクセルに落とす。
//! ピクセルをどこへ出すか (ウィンドウ、テストの期待画像) はこのモジュールの外の仕事。

use kurbo::{Affine, Shape, Stroke};
use peniko::{Color, FontData};
use std::sync::Arc;

use peniko::ImageSampler;
use vello_cpu::{
    Glyph, Image, ImageSource, Level, Pixmap, RasterizerSettings, RenderContext, RenderMode,
    RenderSettings, Resources, TargetInit,
};

/// 曲線を線分に均すときの許容誤差 (画面px)。vello (GPU 版) と同じ値。
const TOLERANCE: f64 = 0.1;
/// 描画に使う追加のスレッド数の上限。上流の実測では 2〜4 で頭打ちになる。
const MAX_THREADS: u16 = 3;

pub struct Frame {
    context: RenderContext,
    /// グリフのキャッシュなど、コマをまたいで持ち越すもの。`context` と対で使う。
    resources: Resources,
    pixmap: Pixmap,
    settings: RenderSettings,
}

impl Frame {
    /// `width` x `height` (物理px) の描画先。SIMD の段とスレッド数は実行環境に合わせて選ぶ。
    pub fn new(width: u16, height: u16) -> Self {
        let threads = std::thread::available_parallelism()
            .map_or(0, |n| u16::try_from(n.get() - 1).unwrap_or(u16::MAX))
            .min(MAX_THREADS);
        Self::with_settings(
            width,
            height,
            RenderSettings {
                level: Level::new(),
                num_threads: threads,
            },
        )
    }

    /// SIMD の段を指定し、描画を呼び出したスレッドだけで行う。テストで環境に依らない
    /// 結果が欲しいときに使う。
    #[cfg(test)]
    pub fn with_level(width: u16, height: u16, level: Level) -> Self {
        Self::with_settings(
            width,
            height,
            RenderSettings {
                level,
                num_threads: 0,
            },
        )
    }

    fn with_settings(width: u16, height: u16, settings: RenderSettings) -> Self {
        Self {
            context: RenderContext::new_with(width, height, settings),
            resources: Resources::new(),
            pixmap: Pixmap::new(width, height),
            settings,
        }
    }

    pub fn width(&self) -> u16 {
        self.context.width()
    }

    pub fn height(&self) -> u16 {
        self.context.height()
    }

    /// 前のコマに積んだものを捨て、大きさが変わっていれば合わせる。
    pub fn begin(&mut self, width: u16, height: u16) {
        if (width, height) == (self.width(), self.height()) {
            self.context.reset();
        } else {
            self.context = RenderContext::new_with(width, height, self.settings);
            self.pixmap.resize(width, height);
        }
    }

    /// 積んだものをピクセルに落とす。中身は乗算済み RGBA。
    pub fn render(&mut self) -> &Pixmap {
        self.context.flush();
        self.context.render_with(
            &mut self.pixmap,
            &mut self.resources,
            RasterizerSettings {
                render_mode: RenderMode::OptimizeSpeed,
                target_init: TargetInit::Clear(Color::BLACK),
                ..RasterizerSettings::default()
            },
        );
        &self.pixmap
    }

    /// ここから [`Frame::pop_layer`] までに積んだものを、まとめて `opacity` の不透明度で重ねる。
    /// 重なった図形どうしは普段どおりに合成してから薄めるので、重なりが濃くならない。
    pub fn push_opacity(&mut self, opacity: f32) {
        self.context.push_opacity_layer(opacity);
    }

    pub fn pop_layer(&mut self) {
        self.context.pop_layer();
    }

    /// `shape` を `transform` で写して塗る。
    pub fn fill(&mut self, transform: Affine, color: Color, shape: &impl Shape) {
        self.context.set_transform(transform);
        self.context.set_paint(color);
        // 矩形は専用の速い経路がある。グリッドの紙と背景はほとんどこれ。
        if let Some(rect) = shape.as_rect() {
            self.context.fill_rect(&rect);
        } else {
            self.context.fill_path(&shape.to_path(tolerance(transform)));
        }
    }

    /// `shape` の輪郭を `transform` で写して描く。線幅も `transform` で拡大縮小される。
    pub fn stroke(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &impl Shape) {
        self.context.set_transform(transform);
        self.context.set_paint(color);
        self.context.set_stroke(stroke.clone());
        self.context
            .stroke_path(&shape.to_path(tolerance(transform)));
    }

    /// グリフ列を描く。`transform` はベースラインの左端を原点とする座標系。
    /// 画像を描く (M12)。`transform` は画素の座標 (左上が原点、1 画素が 1 単位) から
    /// 画面への変換。
    ///
    /// 画像の範囲の矩形を、画像そのものを塗りにして塗る。塗りは図形と同じ座標で効くので、
    /// 塗りの変換は恒等のままでよい。
    pub fn image(&mut self, transform: Affine, pixmap: &Arc<Pixmap>) {
        let rect = kurbo::Rect::new(
            0.0,
            0.0,
            f64::from(pixmap.width()),
            f64::from(pixmap.height()),
        );
        self.context.set_transform(transform);
        self.context.reset_paint_transform();
        self.context.set_paint(Image {
            image: ImageSource::Pixmap(Arc::clone(pixmap)),
            sampler: ImageSampler::default(),
        });
        self.context.fill_rect(&rect);
    }

    pub fn glyphs(
        &mut self,
        font: &FontData,
        size: f32,
        transform: Affine,
        color: Color,
        glyphs: impl Iterator<Item = Glyph> + Clone,
    ) {
        self.context.set_transform(transform);
        self.context.set_paint(color);
        // 失敗しても、描けた字形は描かれている。ステータスラインが欠けるだけで
        // 編集は続けられるので、落とさない。
        let _ = self
            .context
            .glyph_run(&mut self.resources, font)
            .font_size(size)
            .hint(true)
            .fill_glyphs(glyphs);
    }
}

impl Frame {
    /// 置いた文字の字形を描く (M13)。`transform` は文字の座標 (ベースラインの左端が原点) から
    /// 画面への変換。塗りと線は SVG と同じく別々に持ち、どちらも無ければ描かない。
    ///
    /// ステータスラインと違ってヒンティングはしない。回転や拡大のたびに字の形が揺れないため。
    pub fn text_run(
        &mut self,
        run: &crate::text::GlyphRun,
        transform: Affine,
        fill: Option<Color>,
        stroke: Option<(&Stroke, Color)>,
    ) {
        let glyphs = run.glyphs.iter().map(|g| Glyph {
            id: g.id,
            x: g.x,
            y: g.y,
        });
        self.context.set_transform(transform);
        // 字形の一部が描けなくても、図の残りは描ける。落とさない。
        if let Some(color) = fill {
            self.context.set_paint(color);
            let _ = self
                .context
                .glyph_run(&mut self.resources, &run.font)
                .font_size(run.size)
                .normalized_coords(&run.coords)
                .hint(false)
                .fill_glyphs(glyphs.clone());
        }
        if let Some((stroke, color)) = stroke {
            self.context.set_paint(color);
            self.context.set_stroke(stroke.clone());
            let _ = self
                .context
                .glyph_run(&mut self.resources, &run.font)
                .font_size(run.size)
                .normalized_coords(&run.coords)
                .hint(false)
                .stroke_glyphs(glyphs);
        }
    }
}

/// `transform` で拡大されても画面上の誤差が [`TOLERANCE`] に収まるよう、ローカル座標での
/// 許容誤差を出す。拡大中に曲線が角張らないため。
fn tolerance(transform: Affine) -> f64 {
    let scale = transform.determinant().abs().sqrt();
    if scale > f64::EPSILON {
        TOLERANCE / scale
    } else {
        TOLERANCE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Rect;

    #[test]
    fn 塗った色がピクセルに出る() {
        let mut frame = Frame::with_level(4, 4, Level::baseline());
        frame.begin(4, 4);
        frame.fill(
            Affine::IDENTITY,
            Color::from_rgb8(0x12, 0x34, 0x56),
            &Rect::new(0.0, 0.0, 4.0, 4.0),
        );
        let pixel = frame.render().sample(2, 2);
        assert_eq!(
            (pixel.r, pixel.g, pixel.b, pixel.a),
            (0x12, 0x34, 0x56, 0xff)
        );
    }

    #[test]
    fn 画像の画素がそのまま出る() {
        let data = crate::image::ImageData::decode(crate::image::tests::png(2, 2)).unwrap();
        let mut frame = Frame::with_level(4, 4, Level::baseline());
        frame.begin(4, 4);
        // 2倍に拡大して描く。左上の 2x2 が赤、残りは青。
        frame.image(Affine::scale(2.0), data.pixmap());
        let pixmap = frame.render();
        let top_left = pixmap.sample(0, 0);
        let bottom_right = pixmap.sample(3, 3);
        assert_eq!((top_left.r, top_left.b), (0xff, 0x00));
        assert_eq!((bottom_right.r, bottom_right.b), (0x00, 0xff));
    }

    #[test]
    fn 大きさを変えるとピクセルも追従する() {
        let mut frame = Frame::with_level(4, 4, Level::baseline());
        frame.begin(10, 3);
        let pixmap = frame.render();
        assert_eq!((pixmap.width(), pixmap.height()), (10, 3));
    }

    #[test]
    fn 拡大中は許容誤差を細かくする() {
        assert!((tolerance(Affine::scale(4.0)) - TOLERANCE / 4.0).abs() < 1e-12);
        assert_eq!(tolerance(Affine::scale(0.0)), TOLERANCE);
    }
}
