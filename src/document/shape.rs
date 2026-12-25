//! 描画される形 (§3.1)。種類ごとの持ち方と、変換を当てたときの振る舞い。

use std::sync::Arc;

use kurbo::{Affine, BezPath, Ellipse, Point, Rect, Shape as _, Size, Vec2};

use crate::image::ImageData;
use crate::text;

/// 回転を持つ矩形 (§3.1)。
///
/// 軸平行な `rect` を、その中心まわりに `rotation` ラジアン回した形。SVG では
/// `<rect>` に `transform="rotate(...)"` を添えて表す。楕円が回転を持てるのと
/// 揃えてあり、回転させても他のツールで矩形として編集できる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotatedRect {
    pub rect: Rect,
    pub rotation: f64,
}

impl RotatedRect {
    pub fn new(rect: Rect, rotation: f64) -> Self {
        Self { rect, rotation }
    }

    pub fn center(self) -> Point {
        self.rect.center()
    }

    /// 軸平行な `rect` を実際の位置へ運ぶ変換。
    pub fn affine(self) -> Affine {
        Affine::rotate_about(self.rotation, self.center())
    }

    /// 4つの角。回転を適用した実際の位置で返す。
    pub fn corners(self) -> [Point; 4] {
        let affine = self.affine();
        let r = self.rect;
        [
            affine * Point::new(r.x0, r.y0),
            affine * Point::new(r.x1, r.y0),
            affine * Point::new(r.x1, r.y1),
            affine * Point::new(r.x0, r.y1),
        ]
    }

    pub fn bounding_box(self) -> Rect {
        let corners = self.corners();
        corners
            .iter()
            .skip(1)
            .fold(Rect::from_points(corners[0], corners[0]), |acc, p| {
                acc.union_pt(*p)
            })
    }

    pub fn to_path(self) -> BezPath {
        let mut path = self.rect.to_path(PATH_TOLERANCE);
        path.apply_affine(self.affine());
        path
    }

    /// 変換を適用する。矩形でいられなくなったら `None`。
    ///
    /// 一般のアフィン変換をかけると矩形は平行四辺形になる。「回転 + 軸ごとの拡大」に
    /// 分解できるあいだだけ矩形のまま保てる。分解できるのは、自分の回転と変換の
    /// 線形部を合成した行列の2つの列が直交しているとき。せん断が入ると直交しなくなる。
    ///
    /// 鏡映 (負の倍率) は矩形のまま保てる。矩形は自分の横軸で折り返しても同じ形なので、
    /// 縦の列の向きだけが逆になった行列も「回転 + 正の幅と高さ」で表せる。回転は横の列の
    /// 向きから、幅と高さは2つの列の長さから決まるので、縦の列の向きは結果に効かない。
    ///
    /// 回転角は (-90°, 90°] に収める ([`normalize_half_turn`])。回していない矩形を左右に
    /// 反転すると横の列が逆を向き、そのままでは 180° の回転が付く。見た目は同じなのに
    /// SVG に `rotate(180 ...)` が出て、代表点 (回転を適用した左上の角) も反対の角へ移る。
    /// 収めておけば、反転した軸平行な矩形は軸平行な矩形のままで、代表点も見た目の左上になる。
    pub fn transformed(self, affine: Affine) -> Option<Self> {
        let [a, b, c, d, _, _] = affine.as_coeffs();
        let (sin, cos) = self.rotation.sin_cos();
        // 線形部 [[a, c], [b, d]] に自分の回転を合成した行列の列。
        let col0 = Vec2::new(a * cos + c * sin, b * cos + d * sin);
        let col1 = Vec2::new(-a * sin + c * cos, -b * sin + d * cos);
        let (len0, len1) = (col0.hypot(), col1.hypot());
        if len0 < 1e-12 || len1 < 1e-12 {
            return None;
        }
        if (col0.dot(col1) / (len0 * len1)).abs() > 1e-9 {
            return None;
        }
        let size = Size::new(self.rect.width() * len0, self.rect.height() * len1);
        Some(Self {
            rect: Rect::from_center_size(affine * self.center(), size),
            rotation: normalize_half_turn(col0.y.atan2(col0.x)),
        })
    }
}

/// 回転角 (ラジアン、`atan2` の値域) を (-90°, 90°] に収める。
///
/// 矩形も楕円も中心まわりに 180° 回すと同じ形になるので、半回転ぶん足し引きしても形は
/// 変わらない。ちょうど ±90° は計算誤差でどちらにも転ぶので、わずかに +90° 側へ寄せて
/// 同じ形が同じ値になるようにする。
fn normalize_half_turn(angle: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, PI};
    const EPSILON: f64 = 1e-9;
    if angle > FRAC_PI_2 + EPSILON {
        angle - PI
    } else if angle <= -FRAC_PI_2 + EPSILON {
        angle + PI
    } else {
        angle
    }
}

/// 描画される形 (§3.1)。木の葉 ([`super::Object`]) が持つ。
///
/// 矩形と楕円をパスに畳まずに持つのは、SVG に `<rect>` `<ellipse>` として
/// 書き出すため。他のツールで開いたときに図形として編集できる。
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Path(BezPath),
    Rect(RotatedRect),
    Ellipse(Ellipse),
    /// 配置した画像 (M12)。
    Image(Image),
    /// 置いた文字 (M13)。
    Text(Text),
}

/// 置いた文字 (M13)。
///
/// 文字の座標 (1行目のベースラインの左端が原点、y は下向き、1 単位がキャンバスの 1 単位) を
/// 親の座標へ運ぶ変換 `affine` を持つ。画像と同じく一般のアフィン変換で、回転も拡大縮小も
/// 合成して持つ。文字の大きさ `size` は置いたときの値のまま変えない。`s` で拡大しても変換に入り、
/// SVG では `font-size` はそのまま `transform` に倍率が出る (§9)。
///
/// 字の並び (整形の結果) は持たず、要るたびに [`crate::text::layout`] から引く (覚えてある)。
/// 整形は手元のフォントで決まるので、同じファイルでも PC によって幅が変わりうる。
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub content: String,
    /// `font-family` に書く名前。手元に無いフォントでも名前は保つ (描くのは同梱で代える)。
    pub family: String,
    pub size: f64,
    pub affine: Affine,
}

impl Text {
    /// 1行目のベースラインの左端を `origin` に置いた文字。
    pub fn at(origin: Point, content: String, family: String, size: f64) -> Self {
        Self {
            content,
            family,
            size,
            affine: Affine::translate(origin.to_vec2()),
        }
    }

    pub fn layout(&self) -> Arc<text::Layout> {
        text::layout(&self.content, &self.family, self.size)
    }

    /// 文字の座標での範囲 (字の並ぶ帯)。
    pub fn local_bounds(&self) -> Rect {
        self.layout().bounds
    }

    /// 4つの角。左上・右上・右下・左下 (文字の座標で見た向き) の順で、変換後の位置で返す。
    pub fn corners(&self) -> [Point; 4] {
        let r = self.local_bounds();
        [
            self.affine * Point::new(r.x0, r.y0),
            self.affine * Point::new(r.x1, r.y0),
            self.affine * Point::new(r.x1, r.y1),
            self.affine * Point::new(r.x0, r.y1),
        ]
    }

    /// ベースラインの両端。左端は置いた位置 (代表点)、右端は送り幅の終わり (末尾)。
    pub fn baseline_ends(&self) -> (Point, Point) {
        let r = self.local_bounds();
        (
            self.affine * Point::new(r.x0, 0.0),
            self.affine * Point::new(r.x1, 0.0),
        )
    }

    /// 字の並ぶ帯の縁。
    pub fn to_path(&self) -> BezPath {
        let corners = self.corners();
        let mut path = BezPath::new();
        path.move_to(corners[0]);
        for corner in &corners[1..] {
            path.line_to(*corner);
        }
        path.close_path();
        path
    }

    pub fn bounding_box(&self) -> Rect {
        let corners = self.corners();
        corners
            .iter()
            .skip(1)
            .fold(Rect::from_points(corners[0], corners[0]), |acc, p| {
                acc.union_pt(*p)
            })
    }

    /// 点が字の並ぶ帯の内側にあるか。文字は帯の中ならどこでも当たる (§9)。
    pub fn contains(&self, point: Point) -> bool {
        if self.affine.determinant().abs() < 1e-12 {
            return false;
        }
        self.local_bounds().contains(self.affine.inverse() * point)
    }
}

/// 配置した画像 (M12)。
///
/// 画素の座標 (左上が原点、1 画素が 1 単位) を親の座標へ運ぶ変換 `affine` を持つ。変換は
/// 一般のアフィン変換で、回転も軸ごとの拡大もせん断も、合成してそのまま持つ。矩形のように
/// 「回転 + 軸平行な形」へ分解しないのは、画像は鏡映や半回転で見た目が変わるので、分解して
/// 向きの情報を捨てられないため (§9)。SVG では `<image transform="matrix(...)">` になる。
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub affine: Affine,
    /// 画素と元のバイト列。複製しても画素は共有する。
    pub data: Arc<ImageData>,
}

impl Image {
    /// 左上を `origin` に置き、1 画素を 1 単位にした画像。
    pub fn at(origin: Point, data: Arc<ImageData>) -> Self {
        Self {
            affine: Affine::translate(origin.to_vec2()),
            data,
        }
    }

    /// 画素の座標での画像の範囲。
    pub fn pixel_rect(&self) -> Rect {
        self.data.size().to_rect()
    }

    /// 4つの角。左上・右上・右下・左下 (画素の座標で見た向き) の順で、変換後の位置で返す。
    pub fn corners(&self) -> [Point; 4] {
        let r = self.pixel_rect();
        [
            self.affine * Point::new(r.x0, r.y0),
            self.affine * Point::new(r.x1, r.y0),
            self.affine * Point::new(r.x1, r.y1),
            self.affine * Point::new(r.x0, r.y1),
        ]
    }

    /// 縁 (4つの角を結んだ閉じたパス)。当たり判定はこの縁で取る (§9)。
    pub fn to_path(&self) -> BezPath {
        let corners = self.corners();
        let mut path = BezPath::new();
        path.move_to(corners[0]);
        for corner in &corners[1..] {
            path.line_to(*corner);
        }
        path.close_path();
        path
    }

    pub fn bounding_box(&self) -> Rect {
        let corners = self.corners();
        corners
            .iter()
            .skip(1)
            .fold(Rect::from_points(corners[0], corners[0]), |acc, p| {
                acc.union_pt(*p)
            })
    }
}

impl Shape {
    /// 回転を持たない矩形。作図と読み込みはここから始まる。
    pub fn rect(rect: Rect) -> Self {
        Shape::Rect(RotatedRect::new(rect, 0.0))
    }

    /// 輪郭をパスとして得る。当たり判定や描画で形を問わず扱うために使う。
    pub fn to_path(&self) -> BezPath {
        match self {
            Shape::Path(path) => path.clone(),
            Shape::Rect(rect) => rect.to_path(),
            Shape::Ellipse(ellipse) => ellipse.to_path(PATH_TOLERANCE),
            Shape::Image(image) => image.to_path(),
            Shape::Text(text) => text.to_path(),
        }
    }

    pub fn bounding_box(&self) -> Rect {
        match self {
            Shape::Path(path) => path.bounding_box(),
            Shape::Rect(rect) => rect.bounding_box(),
            Shape::Ellipse(ellipse) => ellipse.bounding_box(),
            Shape::Image(image) => image.bounding_box(),
            Shape::Text(text) => text.bounding_box(),
        }
    }

    /// 変換を適用する。
    ///
    /// 楕円はどんなアフィン変換でも楕円のままだが、矩形はせん断が入ると
    /// 平行四辺形になる。そのときだけパスへ落とす。画像は変換を合成して持つので、
    /// どんな変換でも画像のまま。
    pub fn transformed(&self, affine: Affine) -> Shape {
        match self {
            Shape::Path(path) => {
                let mut path = path.clone();
                path.apply_affine(affine);
                Shape::Path(path)
            }
            Shape::Rect(rect) => match rect.transformed(affine) {
                Some(rotated) => Shape::Rect(rotated),
                None => {
                    let mut path = rect.to_path();
                    path.apply_affine(affine);
                    Shape::Path(path)
                }
            },
            Shape::Ellipse(ellipse) => {
                let transformed = affine * *ellipse;
                // 鏡映を含むと、内部の行列が裏返ったまま残る。形は同じ楕円なので、
                // 中心・半径・回転から組み直して、読み込んだ楕円と同じ持ち方に揃える。
                if affine.determinant() < 0.0 {
                    let (radii, rotation) = transformed.radii_and_rotation();
                    Shape::Ellipse(Ellipse::new(transformed.center(), radii, rotation))
                } else {
                    Shape::Ellipse(transformed)
                }
            }
            Shape::Image(image) => Shape::Image(Image {
                affine: affine * image.affine,
                data: Arc::clone(&image.data),
            }),
            Shape::Text(text) => Shape::Text(Text {
                affine: affine * text.affine,
                ..text.clone()
            }),
        }
    }
}

/// 曲線をパスへ近似するときの許容誤差。
const PATH_TOLERANCE: f64 = 0.1;

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn rect() -> RotatedRect {
        RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.0)
    }

    #[test]
    fn 回転を重ねると角度が積み上がる() {
        let mut r = rect();
        for _ in 0..3 {
            r = r
                .transformed(Affine::rotate_about(0.2, r.center()))
                .expect("回転では降格しない");
        }
        assert!((r.rotation - 0.6).abs() < 1e-9);
    }

    #[test]
    fn 回転したあとの拡大も矩形のまま保つ() {
        // 傾いた軸に沿った拡大なので、幅と高さで吸収できる。
        let r = rect().transformed(Affine::rotate(0.4)).unwrap();
        let scaled = r
            .transformed(Affine::scale(2.0))
            .expect("均等な拡大では降格しない");
        assert!((scaled.rect.width() - 160.0).abs() < 1e-9);
        assert!((scaled.rect.height() - 80.0).abs() < 1e-9);
        assert!((scaled.rotation - 0.4).abs() < 1e-9);
    }

    #[test]
    fn 回していない矩形を反転しても回転は付かない() {
        let r = rect();
        let about_center = |sx: f64, sy: f64| {
            Affine::translate(r.center().to_vec2())
                * Affine::scale_non_uniform(sx, sy)
                * Affine::translate(-r.center().to_vec2())
        };
        // 左右、上下、両方 (= 180° 回転)。どれも元と同じ場所に同じ矩形ができる。
        for (sx, sy) in [(-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let flipped = r.transformed(about_center(sx, sy)).unwrap();
            assert!(flipped.rotation.abs() < 1e-12, "({sx},{sy}): {flipped:?}");
            assert!((flipped.rect.x0 - r.rect.x0).abs() < 1e-9, "{flipped:?}");
            assert!((flipped.rect.y0 - r.rect.y0).abs() < 1e-9, "{flipped:?}");
            assert!((flipped.rect.width() - r.rect.width()).abs() < 1e-9);
            assert!((flipped.rect.height() - r.rect.height()).abs() < 1e-9);
        }
    }

    #[test]
    fn 反転した矩形の回転は逆向きの角度になる() {
        // 鏡映した矩形は「回転の向きを逆にした同じ矩形」。半回転ぶんずれた表し方にしない。
        for rotation in [0.5_f64, -1.2, 1.4] {
            let r = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), rotation);
            let flip = Affine::translate(r.center().to_vec2())
                * Affine::scale_non_uniform(-1.0, 1.0)
                * Affine::translate(-r.center().to_vec2());
            let flipped = r.transformed(flip).unwrap();
            assert!((flipped.rotation + rotation).abs() < 1e-9, "{flipped:?}");
            assert!((flipped.rect.x0 - r.rect.x0).abs() < 1e-9);
            assert!((flipped.rect.y0 - r.rect.y0).abs() < 1e-9);
        }
    }

    #[test]
    fn 回転角は半回転の範囲に収まる() {
        let r = rect();
        for degrees in [
            -270.0_f64, -180.0, -135.0, -90.0, 0.0, 90.0, 135.0, 180.0, 270.0,
        ] {
            let turned = r
                .transformed(Affine::rotate_about(degrees.to_radians(), r.center()))
                .unwrap();
            let rotation = turned.rotation.to_degrees();
            assert!(
                rotation > -90.0 && rotation <= 90.0 + 1e-6,
                "{degrees}: {rotation}"
            );
            // 収めても形は同じ
            let expected = RotatedRect::new(r.rect, degrees.to_radians());
            let key = |p: &Point| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
            let (mut a, mut b) = (turned.corners().to_vec(), expected.corners().to_vec());
            a.sort_by_key(key);
            b.sort_by_key(key);
            for (p, q) in a.iter().zip(&b) {
                assert!((*p - *q).hypot() < 1e-6, "{degrees}: {p:?} / {q:?}");
            }
        }
        // ちょうど ±90° は同じ値になる
        let plus = r.transformed(Affine::rotate_about(FRAC_PI_2, r.center()));
        let minus = r.transformed(Affine::rotate_about(-FRAC_PI_2, r.center()));
        assert!((plus.unwrap().rotation - minus.unwrap().rotation).abs() < 1e-6);
    }

    #[test]
    fn せん断が入ると降格する() {
        let sheared = Affine::new([1.0, 0.0, 0.5, 1.0, 0.0, 0.0]);
        assert!(rect().transformed(sheared).is_none());
    }

    #[test]
    fn 回転した矩形の外接矩形は角から求める() {
        let r = RotatedRect::new(
            Rect::new(-10.0, -5.0, 10.0, 5.0),
            std::f64::consts::FRAC_PI_2,
        );
        // 90度回すと縦横が入れ替わる。
        let b = r.bounding_box();
        assert!((b.width() - 10.0).abs() < 1e-9, "幅 {}", b.width());
        assert!((b.height() - 20.0).abs() < 1e-9, "高さ {}", b.height());
    }

    #[test]
    fn 輪郭パスは外接矩形と一致する() {
        for rotation in [0.0_f64, 0.3, 1.2, -0.8] {
            let r = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), rotation);
            let from_path = r.to_path().bounding_box();
            let direct = r.bounding_box();
            assert!(
                (from_path.x0 - direct.x0).abs() < 1e-9
                    && (from_path.y0 - direct.y0).abs() < 1e-9
                    && (from_path.x1 - direct.x1).abs() < 1e-9
                    && (from_path.y1 - direct.y1).abs() < 1e-9,
                "rot={rotation}: パス経由 {from_path:?} / 直接 {direct:?}"
            );
        }
    }
}
