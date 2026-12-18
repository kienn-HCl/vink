//! ドキュメントモデル (仕様書 §3.1)。
//!
//! ルート → レイヤー → (グループ →) オブジェクト の木。SVG のシーングラフに対応させてあり、
//! レイヤーとグループは `<g>`、オブジェクトは `<path>` などに落ちる。レイヤーは最上位の
//! グループで、型は同じ [`Group`] (§9)。
//!
//! グループは剛体変換 (平行移動と回転) だけを持つ ([`Rigid`])。オブジェクトの形は自分の
//! 座標系 (親のグループの内側) で持ち、キャンバス座標へは祖先の変換を重ねて運ぶ。
//! 外から木を読むときは [`Leaf`] を通す。`Leaf` の幾何はキャンバス座標で、`Object` の幾何は
//! 自分の座標系。取り違えないよう、型で分けてある (§9 の性能)。
//!
//! z順 (深さ優先の前順で葉だけを数えた通し番号) はどこにも持たず、外へも出さない。
//! エディタは [`ObjectId`] だけで扱い、順序が要るときは [`Document::leaves`] や
//! [`Document::next_leaf`] で辿る。
//!
//! §3.1 が要求する「すべての編集を Command として表現し undoツリーに積む」層は
//! [`crate::history`] にある。ここはドキュメントの形と当たり判定だけを持ち、
//! 編集はコマンド経由で入ってくる。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use kurbo::{Affine, BezPath, Ellipse, Line, Point, Rect, Shape as _, Size, Vec2};
use kurbo::{ParamCurve as _, ParamCurveNearest as _, PathEl, PathSeg};
use peniko::Color;

use crate::image::ImageData;
use crate::text;

/// キャンバスサイズの既定値。仕様に定めがないので暫定 (§9)。`:resize WxH` で変更する (M4)。
pub const DEFAULT_CANVAS: Size = Size::new(800.0, 600.0);

/// オブジェクトの識別子。生成順に振る (§3.1)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub u64);

/// 線と塗りの指定。`:stroke` `:fill` で変更する (§4.4)。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// `None` は線なし (`stroke="none"`)。塗りと同じ形。
    pub stroke: Option<Color>,
    pub stroke_width: f64,
    pub fill: Option<Color>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            stroke: Some(Color::BLACK),
            stroke_width: 2.0,
            fill: None,
        }
    }
}

/// スタイルの部分的な変更 (§4.4 の `:fill` `:stroke`)。
///
/// 指定した属性だけを変え、残りは対象ごとの元の値を保つ。複数の対象に当てても、
/// 線の色だけを変えたつもりで線幅や塗りまで揃ってしまうことがない。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StylePatch {
    /// 外側の `None` は「変えない」、`Some(None)` は「線なしにする」。
    pub stroke: Option<Option<Color>>,
    pub stroke_width: Option<f64>,
    /// 外側の `None` は「変えない」、`Some(None)` は「塗りなしにする」。
    pub fill: Option<Option<Color>>,
}

impl StylePatch {
    pub fn apply(self, style: Style) -> Style {
        Style {
            stroke: self.stroke.unwrap_or(style.stroke),
            stroke_width: self.stroke_width.unwrap_or(style.stroke_width),
            fill: self.fill.unwrap_or(style.fill),
        }
    }
}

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

/// 描画される形 (§3.1)。木の葉 ([`Object`]) が持つ。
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

/// 木の葉。形は自分の座標系 (親のグループの内側) で持つ。
///
/// 幾何のメソッド (`anchor` `snap_points` `distance_to` など) も自分の座標系で受けて返す。
/// キャンバス座標で読むときは [`Leaf`] を通す。
#[derive(Debug, Clone)]
pub struct Object {
    /// 生成順の識別子 (§3.1)。
    pub id: ObjectId,
    pub shape: Shape,
    pub style: Style,
}

impl Object {
    pub fn bounding_box(&self) -> Rect {
        self.shape.bounding_box()
    }

    /// モーションの飛び先であり、ペーストの持ち手にもなる代表点 (§4.1)。
    ///
    /// 輪郭パスの始点を採る。中心だと図形から離れた位置に落ちてしまい、`w` で飛んだ先で
    /// `dd` や変形が「カーソル直下に何もない」で空振りする。輪郭の始点なら必ず図形の
    /// 上にある。矩形では `R` を押した角と一致し、楕円は右端 (中心 + 横半径) になる。
    pub fn anchor(&self) -> Point {
        match &self.shape {
            Shape::Path(path) => match path.elements().first() {
                Some(PathEl::MoveTo(point)) => *point,
                // パスが空、または MoveTo で始まっていない場合の保険。
                _ => {
                    let b = self.bounding_box();
                    Point::new(b.x0, b.y0)
                }
            },
            // 矩形と楕円は式で出す。輪郭のパスを組み立てて先頭の1点だけ読むと、
            // ヒントジャンプのように全オブジェクト分計算する場面で効いてくる (§9)。
            // 値が輪郭パスの始点と一致することはテストで押さえてある。
            Shape::Rect(rect) => rect.affine() * rect.rect.origin(),
            Shape::Ellipse(ellipse) => {
                let (radii, rotation) = ellipse.radii_and_rotation();
                let (sin, cos) = rotation.sin_cos();
                ellipse.center() + Vec2::new(radii.x * cos, radii.x * sin)
            }
            // 画像の左上 (画素の原点)。置いたときにカーソルがあった位置。
            Shape::Image(image) => image.corners()[0],
            // 1行目のベースラインの左端。置いたときにカーソルがあった位置。
            Shape::Text(text) => text.baseline_ends().0,
        }
    }

    /// 末尾 (§4.1 の `e` の飛び先)。代表点 ([`Object::anchor`]) と対になる点。
    ///
    /// - パス: 最後の頂点。閉じたパスでは閉じる直前の頂点
    /// - 矩形: 代表点の対角の角
    /// - 楕円: 代表点の反対側 (自分の軸の左端)
    /// - 画像: 代表点 (左上) の対角の右下
    /// - 文字: 1行目のベースラインの右端
    ///
    /// 矩形と楕円は輪郭のパスが始点へ戻って閉じるので、「輪郭の最後の点」を採ると楕円では
    /// 代表点と同じ点になり、`e` が `w` と同じ所にしか行けない。矩形の最後の頂点も始点の
    /// 隣の角で、作図の終わりとは関係がない。代表点の向かい側を採れば、`w` と `e` で
    /// 図形の両端を行き来できる (§9)。どれも輪郭の上にある。
    pub fn end_point(&self) -> Point {
        match &self.shape {
            Shape::Path(path) => path
                .elements()
                .iter()
                .rev()
                .find_map(|element| match *element {
                    PathEl::MoveTo(p) | PathEl::LineTo(p) => Some(p),
                    PathEl::QuadTo(_, p) => Some(p),
                    PathEl::CurveTo(_, _, p) => Some(p),
                    PathEl::ClosePath => None,
                })
                .unwrap_or_else(|| self.anchor()),
            Shape::Rect(rect) => rect.corners()[2],
            Shape::Ellipse(ellipse) => {
                let (radii, rotation) = ellipse.radii_and_rotation();
                let (sin, cos) = rotation.sin_cos();
                ellipse.center() - Vec2::new(radii.x * cos, radii.x * sin)
            }
            Shape::Image(image) => image.corners()[2],
            Shape::Text(text) => text.baseline_ends().1,
        }
    }

    /// 注目点 (§4.1 の `F`)。図形どうしを繋ぐときに狙う点で、自分の座標系で返す
    /// (キャンバス座標は [`Leaf::snap_points`])。
    ///
    /// - パス: 各頂点と各線分の中点。頂点を先に並べる (ヒントのラベルは先頭ほど打ちやすい
    ///   文字になり、繋ぐ先は中点より端点のほうが多いため)。閉じたパスの閉じる辺も数える
    /// - 矩形: 4つの角、4辺の中点、中心。回転した矩形では回転後の位置
    /// - 楕円: 四分点4つ (自分の軸の右・下・左・上) と中心。回転した楕円では回転後の位置
    /// - 画像: 矩形と同じく、4つの角、4辺の中点、中心
    /// - 文字: ベースラインの両端、そのあとに帯の4つの角、4辺の中点、中心
    ///
    /// 格子からは外れうる。丸めるのは呼び出し側の仕事ではない (着地は丸めない、§3.2)。
    pub fn snap_points(&self) -> Vec<Point> {
        match &self.shape {
            Shape::Path(path) => {
                let mut vertices: Vec<Point> = Vec::new();
                let mut midpoints = Vec::new();
                for segment in path.segments() {
                    let (start, end) = (segment.start(), segment.end());
                    for point in [start, end] {
                        if !vertices.contains(&point) {
                            vertices.push(point);
                        }
                    }
                    if start != end {
                        midpoints.push(segment.eval(0.5));
                    }
                }
                vertices.extend(midpoints);
                vertices
            }
            Shape::Rect(rect) => corners_midpoints_center(rect.corners()),
            Shape::Image(image) => corners_midpoints_center(image.corners()),
            Shape::Text(text) => {
                let (start, end) = text.baseline_ends();
                let mut points = vec![start, end];
                points.extend(corners_midpoints_center(text.corners()));
                points
            }
            Shape::Ellipse(ellipse) => {
                let (radii, rotation) = ellipse.radii_and_rotation();
                let center = ellipse.center();
                let rotate = Affine::rotate(rotation);
                [
                    Vec2::new(radii.x, 0.0),
                    Vec2::new(0.0, radii.y),
                    Vec2::new(-radii.x, 0.0),
                    Vec2::new(0.0, -radii.y),
                ]
                .into_iter()
                .map(|offset| center + (rotate * offset.to_point()).to_vec2())
                .chain([center])
                .collect()
            }
        }
    }

    /// 点から図形までの距離。カーソル直下の判定に使う (§3.2)。点は自分の座標系で渡す
    /// ([`Leaf::to_local`])。
    ///
    /// 線の上に乗っているかを見たいので、塗りの内側かどうかではなく
    /// 輪郭までの距離を測る。
    pub fn distance_to(&self, point: Point) -> f64 {
        // 文字は輪郭を狙わせない。帯の中ならどこでも当たる (§9)。
        if let Shape::Text(text) = &self.shape
            && text.contains(point)
        {
            return 0.0;
        }
        self.shape
            .to_path()
            .segments()
            .map(|segment: PathSeg| segment.nearest(point, DISTANCE_ACCURACY).distance_sq)
            .fold(f64::INFINITY, f64::min)
            .sqrt()
    }

    /// 線分から図形までの距離。通過ルールの判定に使う (§4.1)。自分の座標系。
    pub fn distance_to_line(&self, line: Line) -> f64 {
        if let Shape::Text(text) = &self.shape
            && (text.contains(line.p0) || text.contains(line.p1))
        {
            return 0.0;
        }
        self.shape
            .to_path()
            .segments()
            .map(|segment| segment_to_line_distance(segment, line))
            .fold(f64::INFINITY, f64::min)
    }

    pub fn translate(&mut self, delta: Vec2) {
        self.apply_affine(Affine::translate(delta));
    }

    pub fn apply_affine(&mut self, affine: Affine) {
        self.shape = self.shape.transformed(affine);
    }
}

/// 四角形の注目点。4つの角、4辺の中点、中心 (角の平均) の順。
fn corners_midpoints_center(corners: [Point; 4]) -> Vec<Point> {
    let mut points = corners.to_vec();
    for i in 0..4 {
        points.push(corners[i].midpoint(corners[(i + 1) % 4]));
    }
    points.push(corners[0].midpoint(corners[2]));
    points
}

/// 距離計算の許容誤差。カーソル判定はグリッド単位なので、これで十分細かい。
const DISTANCE_ACCURACY: f64 = 0.1;

/// 図形のセグメントと線分の距離。
fn segment_to_line_distance(segment: PathSeg, line: Line) -> f64 {
    match segment {
        PathSeg::Line(other) => line_to_line_distance(other, line),
        // 曲線は細かい弦に分けて線分同士で測る。カーソルはグリッド単位で動くので、この細かさで足りる。
        curve => {
            let mut from = curve.eval(0.0);
            let mut nearest = f64::INFINITY;
            for i in 1..=CURVE_CHORDS {
                let to = curve.eval(i as f64 / CURVE_CHORDS as f64);
                nearest = nearest.min(line_to_line_distance(Line::new(from, to), line));
                from = to;
            }
            nearest
        }
    }
}

/// 曲線を通過ルールで測るときの弦の数。
const CURVE_CHORDS: usize = 32;

/// 線分同士の最短距離。交差していれば 0。
fn line_to_line_distance(a: Line, b: Line) -> f64 {
    if lines_cross(a, b) {
        return 0.0;
    }
    // 交差しないなら、最短点はどちらかの端点にある。
    [
        a.nearest(b.p0, DISTANCE_ACCURACY).distance_sq,
        a.nearest(b.p1, DISTANCE_ACCURACY).distance_sq,
        b.nearest(a.p0, DISTANCE_ACCURACY).distance_sq,
        b.nearest(a.p1, DISTANCE_ACCURACY).distance_sq,
    ]
    .into_iter()
    .fold(f64::INFINITY, f64::min)
    .sqrt()
}

/// 2つの線分が互いをまたいでいるか。端点が触れるだけの場合は距離計算に任せる。
fn lines_cross(a: Line, b: Line) -> bool {
    let cross = |u: Vec2, v: Vec2| u.x * v.y - u.y * v.x;
    let ab = a.p1 - a.p0;
    let bb = b.p1 - b.p0;
    let d1 = cross(bb, a.p0 - b.p0);
    let d2 = cross(bb, a.p1 - b.p0);
    let d3 = cross(ab, b.p0 - a.p0);
    let d4 = cross(ab, b.p1 - a.p0);
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
}

/// グループの変換。原点まわりに `angle` ラジアン回してから `offset` だけ平行移動する (§9)。
///
/// 拡大縮小とせん断は持たない。持つと線の太さが記録した値と画面で食い違い、当たり判定で
/// 距離が保たれなくなる。剛体変換どうしの合成と逆は剛体変換なので、木のどの深さでも
/// キャンバス座標への変換は剛体のまま。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rigid {
    pub angle: f64,
    pub offset: Vec2,
}

impl Rigid {
    pub const IDENTITY: Self = Self {
        angle: 0.0,
        offset: Vec2::ZERO,
    };

    pub fn is_identity(self) -> bool {
        self == Self::IDENTITY
    }

    /// 同じ変換をアフィン変換で。SVG の `translate(..) rotate(..)` と同じ順。
    pub fn affine(self) -> Affine {
        if self.angle == 0.0 {
            Affine::translate(self.offset)
        } else {
            Affine::translate(self.offset) * Affine::rotate(self.angle)
        }
    }

    /// 一般のアフィン変換を、剛体の部分と残りに分ける (`affine = rigid.affine() * rest`)。
    ///
    /// 回転は横軸の像の向きから決める。残りは平行移動を持たず、横軸を正の横軸へ送る
    /// (拡大縮小・せん断・鏡映だけが残る)。剛体変換を渡せば残りは恒等変換になる。
    /// 誤差で恒等変換からわずかにずれたものは恒等変換に揃える。子へ焼き込むかどうかを
    /// 恒等変換との比較で決めるので、回すたびに子の座標が揺れないようにするため。
    pub fn split(affine: Affine) -> (Self, Affine) {
        let [a, b, _, _, e, f] = affine.as_coeffs();
        let angle = if a == 0.0 && b == 0.0 {
            0.0
        } else {
            b.atan2(a)
        };
        let rigid = Self {
            angle,
            offset: Vec2::new(e, f),
        };
        let rest = rigid.affine().inverse() * affine;
        let near_identity = rest
            .as_coeffs()
            .iter()
            .zip(Affine::IDENTITY.as_coeffs())
            .all(|(x, y)| (x - y).abs() < 1e-12);
        (
            rigid,
            if near_identity {
                Affine::IDENTITY
            } else {
                rest
            },
        )
    }
}

/// 親の座標系の変換 `world` に、グループの変換を重ねる。恒等なら掛けない。
fn compose(world: Affine, rigid: Rigid) -> Affine {
    if rigid.is_identity() {
        world
    } else {
        world * rigid.affine()
    }
}

/// グループ (§3.1)。レイヤーもこの型で、ルートの直下にあるものがレイヤーになる。
#[derive(Debug, Clone)]
pub struct Group {
    /// オブジェクトと同じ通し番号から振る。居場所 ([`Placement`]) の親を指すのに使う。
    pub id: ObjectId,
    /// レイヤーの名前。SVG の `<g id=...>` になる。名前の無いグループもある。
    pub name: Option<String>,
    /// 子の座標系から親の座標系への変換。
    pub transform: Rigid,
    /// 子。並び順が z順 (後ろほど上)。
    pub children: Vec<Node>,
    /// 隠しているか (§4.4 の `:layerhide`)。レイヤーだけが使う。隠したレイヤーは描かず、
    /// モーション・ヒント・選択・オペレータからも見えない。
    pub hidden: bool,
    /// ロックしているか (§4.4 の `:layerlock`)。レイヤーだけが使う。描くが、モーション・
    /// ヒント・選択・オペレータからは見えない。
    pub locked: bool,
}

impl Group {
    /// 末尾に子を足す。読み込みとテストで木を組み立てるのに使う。
    pub fn push(&mut self, node: impl Into<Node>) {
        self.children.push(node.into());
    }

    /// `id` の居場所 (親、親の中の位置、親の座標系の変換)。`world` はこのグループの
    /// 子の座標系からキャンバス座標への変換。
    fn locate(&self, id: ObjectId, world: Affine) -> Option<(&Group, usize, Affine)> {
        if let Some(index) = self.children.iter().position(|c| c.id() == id) {
            return Some((self, index, world));
        }
        self.children.iter().find_map(|child| match child {
            Node::Group(group) => group.locate(id, compose(world, group.transform)),
            Node::Object(_) => None,
        })
    }

    fn locate_mut(&mut self, id: ObjectId) -> Option<(&mut Group, usize)> {
        if let Some(index) = self.children.iter().position(|c| c.id() == id) {
            return Some((self, index));
        }
        self.children.iter_mut().find_map(|child| match child {
            Node::Group(group) => group.locate_mut(id),
            Node::Object(_) => None,
        })
    }

    /// 子をすべて消すと空になるか。空になるグループは自分ごと消す ([`Document::placements_for_delete`])。
    ///
    /// `keep` は空になっても残すグループ (束ねるときの行き先)。
    fn emptied_by(&self, ids: &HashSet<ObjectId>, keep: ObjectId) -> bool {
        self.id != keep
            && !self.children.is_empty()
            && self.children.iter().all(|child| {
                ids.contains(&child.id())
                    || matches!(child, Node::Group(group) if group.emptied_by(ids, keep))
            })
    }

    /// 消すものの居場所を前順で集める。丸ごと消えるものはその子へ降りない。
    fn collect_deletions(&self, ids: &HashSet<ObjectId>, keep: ObjectId, out: &mut Vec<Placement>) {
        for (index, child) in self.children.iter().enumerate() {
            let whole = ids.contains(&child.id())
                || matches!(child, Node::Group(group) if group.emptied_by(ids, keep));
            if whole {
                out.push(Placement {
                    parent: self.id,
                    index,
                    node: child.clone(),
                });
            } else if let Node::Group(group) = child {
                group.collect_deletions(ids, keep, out);
            }
        }
    }
}

/// 木の節。葉がオブジェクト、枝がグループ。
#[derive(Debug, Clone)]
pub enum Node {
    Object(Object),
    Group(Group),
}

impl From<Object> for Node {
    fn from(object: Object) -> Self {
        Node::Object(object)
    }
}

impl From<Group> for Node {
    fn from(group: Group) -> Self {
        Node::Group(group)
    }
}

impl Node {
    pub fn id(&self) -> ObjectId {
        match self {
            Node::Object(object) => object.id,
            Node::Group(group) => group.id,
        }
    }

    /// 親の座標系で変換する。
    ///
    /// グループは剛体の部分を自分の変換に取り込み、残り (拡大縮小・せん断・鏡映) は
    /// 子の座標へ焼き込む (§9)。剛体変換なら中の矩形や楕円は図形のまま残る。
    pub fn transform_by(&mut self, affine: Affine) {
        match self {
            Node::Object(object) => object.apply_affine(affine),
            Node::Group(group) => {
                let (rigid, rest) = Rigid::split(affine * group.transform.affine());
                group.transform = rigid;
                if rest != Affine::IDENTITY {
                    for child in &mut group.children {
                        child.transform_by(rest);
                    }
                }
            }
        }
    }

    /// 中のオブジェクト (葉ならそれ自身) をすべて書き換える。スタイルの変更に使う。
    pub fn for_each_object(&mut self, f: &mut impl FnMut(&mut Object)) {
        match self {
            Node::Object(object) => f(object),
            Node::Group(group) => {
                for child in &mut group.children {
                    child.for_each_object(f);
                }
            }
        }
    }

    /// 平行移動する。グループは自分の変換だけを動かし、子には触れない。
    pub fn translate(&mut self, delta: Vec2) {
        match self {
            Node::Object(object) => object.translate(delta),
            Node::Group(group) => group.transform.offset += delta,
        }
    }

    /// 代表点 (§4.1)。`world` はこの節の親の座標系からキャンバス座標への変換で、
    /// 返すのはキャンバス座標。グループは前順で最初の葉の代表点。葉が無ければ `None`。
    pub fn anchor(&self, world: Affine) -> Option<Point> {
        match self {
            Node::Object(object) => Some(world * object.anchor()),
            Node::Group(group) => {
                let world = compose(world, group.transform);
                group.children.iter().find_map(|child| child.anchor(world))
            }
        }
    }
}

/// 葉の座標系からキャンバス座標への剛体変換。`canvas = R(θ)·local + offset`。
///
/// 葉を辿るたびに持ち回るので、アフィン変換 (6値) と逆変換を2つ抱えるより小さく、
/// 三角関数を引き直さずに済む形 (cos, sin, 平行移動) で持つ。逆変換は回転の転置なので
/// 別に持たなくてよい。恒等変換では掛け算の結果がちょうど元の値になる。
#[derive(Debug, Clone, Copy, PartialEq)]
struct World {
    cos: f64,
    sin: f64,
    offset: Vec2,
    /// 恒等変換か。グループを使わない文書ではすべての葉がこれで、打鍵ごとに全部の葉を
    /// 見る当たり判定から掛け算を省く。
    identity: bool,
}

impl World {
    const IDENTITY: Self = Self {
        cos: 1.0,
        sin: 0.0,
        offset: Vec2::ZERO,
        identity: true,
    };

    /// 剛体のアフィン変換から。木の中の変換はどこでも剛体なので、係数をそのまま読める。
    fn from_affine(affine: Affine) -> Self {
        if affine == Affine::IDENTITY {
            return Self::IDENTITY;
        }
        let [cos, sin, _, _, x, y] = affine.as_coeffs();
        Self {
            cos,
            sin,
            offset: Vec2::new(x, y),
            identity: false,
        }
    }

    fn affine(self) -> Affine {
        Affine::new([
            self.cos,
            self.sin,
            -self.sin,
            self.cos,
            self.offset.x,
            self.offset.y,
        ])
    }

    /// 内側にグループの変換を重ねる。
    fn then(self, rigid: Rigid) -> Self {
        if rigid.is_identity() {
            return self;
        }
        let (sin, cos) = rigid.angle.sin_cos();
        Self {
            cos: self.cos * cos - self.sin * sin,
            sin: self.sin * cos + self.cos * sin,
            offset: self.offset + self.rotate(rigid.offset),
            identity: false,
        }
    }

    fn rotate(self, v: Vec2) -> Vec2 {
        Vec2::new(
            self.cos * v.x - self.sin * v.y,
            self.sin * v.x + self.cos * v.y,
        )
    }

    fn apply(self, local: Point) -> Point {
        if self.identity {
            return local;
        }
        (self.rotate(local.to_vec2()) + self.offset).to_point()
    }

    /// 誤差の範囲で恒等変換か。束ねるときに、焼き込むまでもないものを見分ける。
    fn is_near_identity(self) -> bool {
        self.identity
            || ((self.cos - 1.0).abs() < 1e-12
                && self.sin.abs() < 1e-12
                && self.offset.hypot() < 1e-9)
    }

    fn apply_inverse(self, canvas: Point) -> Point {
        if self.identity {
            return canvas;
        }
        let d = canvas.to_vec2() - self.offset;
        Point::new(
            self.cos * d.x + self.sin * d.y,
            -self.sin * d.x + self.cos * d.y,
        )
    }
}

/// 木の中の葉を1つ、キャンバス座標への変換と一緒に読んだもの。
///
/// 幾何を返すメソッドはすべてキャンバス座標で受けて返す。`object` の幾何は自分の座標系
/// (親のグループの内側) なので、直接読むときは [`Leaf::to_local`] で揃えてから使う。
#[derive(Debug, Clone, Copy)]
pub struct Leaf<'a> {
    pub object: &'a Object,
    /// 自分が入っているレイヤー。`:set focus` が今のレイヤーかどうかを見る (§4.4)。
    layer: Option<ObjectId>,
    /// 自分の座標系からキャンバス座標への変換。祖先のグループの変換を重ねたもの。
    /// 同じグループの子は同じ値を共有し、グループに入るときに1回だけ求める (§9)。
    world: World,
}

impl<'a> Leaf<'a> {
    pub fn id(&self) -> ObjectId {
        self.object.id
    }

    /// 自分が入っているレイヤー。
    pub fn layer(&self) -> Option<ObjectId> {
        self.layer
    }

    /// 自分の座標系からキャンバス座標への変換。
    pub fn world(&self) -> Affine {
        self.world.affine()
    }

    /// 祖先のグループがどれも変換を持たない (自分の座標系がキャンバス座標と同じ)。
    pub fn is_untransformed(&self) -> bool {
        self.world.identity
    }

    /// キャンバス座標の点を、このオブジェクトの座標系へ移す。
    ///
    /// 変換は剛体なので距離を変えない。当たり判定の許容半径も外接矩形による粗い判定も、
    /// 移した先でそのまま使える (§9)。
    pub fn to_local(self, canvas: Point) -> Point {
        self.world.apply_inverse(canvas)
    }

    /// 代表点 (§4.1)。キャンバス座標。
    pub fn anchor(&self) -> Point {
        self.world.apply(self.object.anchor())
    }

    /// 末尾 (§4.1 の `e`)。キャンバス座標。
    pub fn end_point(&self) -> Point {
        self.world.apply(self.object.end_point())
    }

    /// 注目点 (§4.1 の `F`)。キャンバス座標。
    pub fn snap_points(&self) -> Vec<Point> {
        let mut points = self.object.snap_points();
        if !self.is_untransformed() {
            for point in &mut points {
                *point = self.world.apply(*point);
            }
        }
        points
    }

    /// キャンバス座標の外接矩形。
    pub fn bounding_box(&self) -> Rect {
        if self.is_untransformed() {
            self.object.bounding_box()
        } else {
            self.object.shape.transformed(self.world()).bounding_box()
        }
    }

    /// キャンバス座標の矩形に完全に収まっているか (§4.3 の `<C-v>`)。
    ///
    /// 折れ線ではバウンディングボックスの包含が全頂点の包含と等しい。
    pub fn is_within(&self, rect: Rect) -> bool {
        let b = self.bounding_box();
        rect.x0 <= b.x0 && rect.y0 <= b.y0 && b.x1 <= rect.x1 && b.y1 <= rect.y1
    }
}

/// 葉を深さ優先の前順に辿る ([`Document::leaves`])。この順が z順 (§3.1)。
///
/// いま辿っている階層 (`nodes` と `world`) はスタックの外に置く。グループを使わない文書では
/// スタックに一度も触れず、確保もしない。
pub struct Leaves<'a> {
    nodes: std::slice::Iter<'a, Node>,
    world: World,
    /// 入ったグループの外側の、続きと変換。
    outer: Vec<(std::slice::Iter<'a, Node>, World)>,
    /// 辿らないレイヤー。根から辿るときだけ効く。
    skip: LayerSkip,
    /// いま辿っているレイヤー。根から辿るときはレイヤーに入るたびに変わる。
    layer: Option<ObjectId>,
    /// 根から辿っているか (根の直下に入ったらそれがレイヤー)。
    from_root: bool,
}

/// 葉を辿るときに飛ばすレイヤー (§4.4 の `:layerhide` `:layerlock`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerSkip {
    /// 飛ばさない。根以外から辿るとき (その節の下は全部見る)。
    Nothing,
    /// 隠したレイヤーを飛ばす。描画が辿る。
    Hidden,
    /// 隠したレイヤーとロックしたレイヤーを飛ばす。モーションや当たり判定が辿る。
    HiddenOrLocked,
}

impl LayerSkip {
    fn skips(self, layer: &Group) -> bool {
        match self {
            Self::Nothing => false,
            Self::Hidden => layer.hidden,
            Self::HiddenOrLocked => layer.hidden || layer.locked,
        }
    }
}

impl<'a> Leaves<'a> {
    /// グループに入る。まれな枝なので、葉を返す本筋から外に出しておく。
    #[cold]
    fn enter(&mut self, group: &'a Group) {
        // 根の直下 (レイヤー) だけを見る。グループを使わない文書でも、ここはレイヤーごとに1回。
        if self.outer.is_empty() && self.from_root {
            if self.skip.skips(group) {
                return;
            }
            self.layer = Some(group.id);
        }
        let inner = self.world.then(group.transform);
        let rest = std::mem::replace(&mut self.nodes, group.children.iter());
        self.outer.push((rest, self.world));
        self.world = inner;
    }

    /// グループを出て外側の続きへ戻る。外側が無ければ (辿り終えたら) `false`。
    #[cold]
    fn leave(&mut self) -> bool {
        match self.outer.pop() {
            Some((nodes, world)) => {
                self.nodes = nodes;
                self.world = world;
                true
            }
            None => false,
        }
    }
}

impl<'a> Iterator for Leaves<'a> {
    type Item = Leaf<'a>;

    #[inline]
    fn next(&mut self) -> Option<Leaf<'a>> {
        loop {
            match self.nodes.next() {
                Some(Node::Object(object)) => {
                    return Some(Leaf {
                        object,
                        layer: self.layer,
                        world: self.world,
                    });
                }
                Some(Node::Group(group)) => self.enter(group),
                None => {
                    if !self.leave() {
                        return None;
                    }
                }
            }
        }
    }
}

/// 節の居場所。undo で元の位置へ戻せるように、親と親の中の並び順を覚える (§9)。
#[derive(Debug, Clone)]
pub struct Placement {
    /// 親のグループ。レイヤーなら [`ROOT`]。
    pub parent: ObjectId,
    pub index: usize,
    pub node: Node,
}

/// 同じ親の中での並び替えで、1つの節がどこからどこへ移ったか (§4.1 の `>` `<`)。
///
/// 動いたものそれぞれについて、移動前と移動後の位置を持つ。動かなかったものの相対順は
/// 変わらないので、動いたものを抜いてから行き先の昇順に差し込めば移動後の並びに、
/// 移動前の位置へ差し込めば元の並びに戻る ([`crate::history::CommandKind::Reorder`])。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reposition {
    pub id: ObjectId,
    /// 並び替えの起きた親 (グループかレイヤー)。親をまたいでは動かさない。
    pub parent: ObjectId,
    pub from: usize,
    pub to: usize,
}

/// レイヤーの名前・表示・ロック (§4.4 の `:layername` `:layerhide` `:layerlock`)。
///
/// 履歴の `Layer` が前後の値を持つ。中身 (子) は含まないので、レイヤーが大きくても軽い。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerState {
    pub name: Option<String>,
    pub hidden: bool,
    pub locked: bool,
}

/// 木の根の ID。根の子がレイヤー。根そのものはオブジェクトでもレイヤーでもない。
pub const ROOT: ObjectId = ObjectId(u64::MAX);

#[derive(Debug, Clone)]
pub struct Document {
    /// キャンバスの論理サイズ。SVG の width/height と viewBox になる。
    /// 変更は `:resize` (履歴に積む) から行う。
    pub canvas: Size,
    /// 木の根。子はすべてレイヤー (グループ) で、少なくとも1枚ある。
    root: Group,
    /// 追記先のレイヤー (今のレイヤー)。`o` で作ったレイヤーか、`:layer` で選んだレイヤー。
    active_layer: ObjectId,
    /// 次に振る ID。オブジェクトもグループも同じ通し番号から取る。
    next_id: u64,
    /// トレース用の下敷き (§4.4 の `:background`、M12)。キャンバス座標の画像。
    ///
    /// 木の外に置くので、モーションもヒントもオペレータも届かない。描画ではすべての
    /// オブジェクトとグリッドより下に薄く敷く。変更は `:background` `:nobackground`
    /// (履歴に積む) から行う。
    pub background: Option<Image>,
    /// `:w` の保存先。一度も保存していなければ `None`。
    ///
    /// 未保存かどうかはドキュメントではなく履歴が知っている (保存した時点のノードと
    /// 現在位置の比較 / [`crate::history::History::is_modified`])。
    pub file: Option<PathBuf>,
}

impl Default for Document {
    fn default() -> Self {
        let mut document = Self {
            canvas: DEFAULT_CANVAS,
            root: Group {
                id: ROOT,
                name: None,
                transform: Rigid::IDENTITY,
                children: Vec::new(),
                hidden: false,
                locked: false,
            },
            active_layer: ROOT,
            next_id: 0,
            background: None,
            file: None,
        };
        let layer = document.new_layer("layer0");
        document.replace_layers(vec![layer]);
        document
    }
}

impl Document {
    /// レイヤーを下から順に。
    pub fn layers(&self) -> impl Iterator<Item = &Group> {
        self.root.children.iter().filter_map(|node| match node {
            Node::Group(group) => Some(group),
            Node::Object(_) => None,
        })
    }

    /// レイヤーをまるごと差し替える。SVG の読み込みで使う。追記先は最も上のレイヤーになる。
    pub fn replace_layers(&mut self, layers: Vec<Group>) {
        let mut layers = layers;
        if layers.is_empty() {
            layers.push(self.new_layer("layer0"));
        }
        // 読み込んだ文書では最も上のレイヤーに描く。下のレイヤーに描くと上のものに隠れるため。
        self.active_layer = layers[layers.len() - 1].id;
        self.root.children = layers.into_iter().map(Node::Group).collect();
    }

    pub fn set_canvas(&mut self, size: Size) {
        self.canvas = size;
    }

    /// 下敷きを差し替える。履歴 (`CommandKind::Background`) からだけ呼ぶ。
    pub fn set_background(&mut self, background: Option<Image>) {
        self.background = background;
    }

    fn fresh_id(&mut self) -> ObjectId {
        let id = ObjectId(self.next_id);
        self.next_id += 1;
        id
    }

    /// 新しい ID を振ったオブジェクトを組み立てる。ドキュメントにはまだ入れない。
    ///
    /// 挿入は編集コマンド経由で行うので (§3.1)、ここでは ID の発行だけを引き受ける。
    pub fn new_object(&mut self, shape: Shape, style: Style) -> Object {
        Object {
            id: self.fresh_id(),
            shape,
            style,
        }
    }

    /// 新しい ID を振った空のグループ。ドキュメントにはまだ入れない。
    pub fn new_group(&mut self, transform: Rigid) -> Group {
        Group {
            id: self.fresh_id(),
            name: None,
            transform,
            children: Vec::new(),
            hidden: false,
            locked: false,
        }
    }

    /// 新しい ID を振った空のレイヤー。ドキュメントにはまだ入れない。
    pub fn new_layer(&mut self, name: impl Into<String>) -> Group {
        Group {
            name: Some(name.into()),
            ..self.new_group(Rigid::IDENTITY)
        }
    }

    /// 節とその子孫すべてに新しい ID を振り直す。貼り付けで複製を作るときに使う (§9)。
    pub fn renumber(&mut self, node: &mut Node) {
        match node {
            Node::Object(object) => object.id = self.fresh_id(),
            Node::Group(group) => {
                group.id = self.fresh_id();
                for child in &mut group.children {
                    self.renumber(child);
                }
            }
        }
    }

    /// 葉 (オブジェクト) の数。モーションが数える数でもある。
    pub fn leaf_count(&self) -> usize {
        self.leaves().count()
    }

    /// 葉を z順 (深さ優先の前順) に。キャンバス座標への変換が付いてくる。
    ///
    /// 隠したレイヤーとロックしたレイヤーの葉は含めない (§4.4)。モーション・ヒント・選択・
    /// オペレータの対象はすべてここから引くので、それらからは見えなくなる。
    pub fn leaves(&self) -> Leaves<'_> {
        self.leaves_skipping(LayerSkip::HiddenOrLocked)
    }

    /// 描く葉を z順に。隠したレイヤーの葉だけを含めない (ロックしたレイヤーは描く)。
    pub fn drawn_leaves(&self) -> Leaves<'_> {
        self.leaves_skipping(LayerSkip::Hidden)
    }

    fn leaves_skipping(&self, skip: LayerSkip) -> Leaves<'_> {
        Leaves {
            nodes: self.root.children.iter(),
            world: World::IDENTITY,
            outer: Vec::new(),
            skip,
            layer: None,
            from_root: true,
        }
    }

    /// ID の指す葉。グループや、無い ID なら `None`。
    pub fn leaf(&self, id: ObjectId) -> Option<Leaf<'_>> {
        let (parent, index, world) = self.root.locate(id, Affine::IDENTITY)?;
        match &parent.children[index] {
            Node::Object(object) => Some(Leaf {
                object,
                layer: self.layer_of(id),
                world: World::from_affine(world),
            }),
            Node::Group(_) => None,
        }
    }

    /// `after` の次の葉 (§4.1 の `w`)。`None` なら最初の葉。`after` が最後なら `None`。
    pub fn next_leaf(&self, after: Option<ObjectId>) -> Option<Leaf<'_>> {
        let mut leaves = self.leaves();
        if let Some(id) = after {
            leaves.find(|leaf| leaf.id() == id)?;
        }
        leaves.next()
    }

    /// `before` の前の葉 (§4.1 の `b`)。`None` なら最後の葉。`before` が最初なら `None`。
    pub fn prev_leaf(&self, before: Option<ObjectId>) -> Option<Leaf<'_>> {
        let mut previous = None;
        for leaf in self.leaves() {
            if Some(leaf.id()) == before {
                return previous;
            }
            previous = Some(leaf);
        }
        match before {
            None => previous,
            Some(_) => None,
        }
    }

    /// ID の指すオブジェクト。形は自分の座標系のまま。
    #[cfg(test)]
    pub fn object_by_id(&self, id: ObjectId) -> Option<&Object> {
        let (parent, index, _) = self.root.locate(id, Affine::IDENTITY)?;
        match &parent.children[index] {
            Node::Object(object) => Some(object),
            Node::Group(_) => None,
        }
    }

    /// ID の指す節がドキュメントにあるか。
    pub fn contains(&self, id: ObjectId) -> bool {
        self.root.locate(id, Affine::IDENTITY).is_some()
    }

    /// ID を z順 (深さ優先の前順) に並べ直す。重複とドキュメントに無いものは落とす。
    pub fn in_z_order(&self, ids: &[ObjectId]) -> Vec<ObjectId> {
        fn walk(group: &Group, wanted: &HashSet<ObjectId>, out: &mut Vec<ObjectId>) {
            for child in &group.children {
                if wanted.contains(&child.id()) {
                    out.push(child.id());
                }
                if let Node::Group(group) = child {
                    walk(group, wanted, out);
                }
            }
        }
        let wanted: HashSet<ObjectId> = ids.iter().copied().collect();
        let mut out = Vec::with_capacity(wanted.len());
        walk(&self.root, &wanted, &mut out);
        out
    }

    /// 節の居場所 (親の ID と親の中の並び順)。
    pub fn location(&self, id: ObjectId) -> Option<(ObjectId, usize)> {
        let (parent, index, _) = self.root.locate(id, Affine::IDENTITY)?;
        Some((parent.id, index))
    }

    /// 親の子の数。並び替えの端を決めるのに使う。
    pub fn child_count(&self, parent: ObjectId) -> usize {
        self.group(parent).map_or(0, |group| group.children.len())
    }

    fn group(&self, id: ObjectId) -> Option<&Group> {
        if id == ROOT {
            return Some(&self.root);
        }
        let (parent, index, _) = self.root.locate(id, Affine::IDENTITY)?;
        match &parent.children[index] {
            Node::Group(group) => Some(group),
            Node::Object(_) => None,
        }
    }

    fn group_mut(&mut self, id: ObjectId) -> Option<&mut Group> {
        if id == ROOT {
            return Some(&mut self.root);
        }
        let (parent, index) = self.root.locate_mut(id)?;
        match &mut parent.children[index] {
            Node::Group(group) => Some(group),
            Node::Object(_) => None,
        }
    }

    /// 節を、祖先の変換を焼き込んでキャンバス座標で持ち直したもの。ヤンクに使う。
    ///
    /// 祖先の変換は剛体なので、矩形や楕円は図形のまま、グループは変換を持ち替えるだけで済む。
    pub fn canvas_node(&self, id: ObjectId) -> Option<Node> {
        let (parent, index, world) = self.root.locate(id, Affine::IDENTITY)?;
        let mut node = parent.children[index].clone();
        if world != Affine::IDENTITY {
            node.transform_by(world);
        }
        Some(node)
    }

    /// `ids` を消すときの居場所。削除コマンドを組み立てるのに使う。
    ///
    /// 子がすべて消えるグループは、子の代わりにグループごと消す。空の `<g>` を残すと、
    /// 葉を辿るモーションでは指せないまま SVG にだけ溜まっていくため (§9)。レイヤーは
    /// 空になっても残す。前順に並べて返す。
    pub fn placements_for_delete(&self, ids: &[ObjectId]) -> Vec<Placement> {
        self.placements_for_removal(ids, ROOT)
    }

    /// [`Document::placements_for_delete`] と同じだが、`keep` のグループは空になっても残す。
    fn placements_for_removal(&self, ids: &[ObjectId], keep: ObjectId) -> Vec<Placement> {
        let ids: HashSet<ObjectId> = ids.iter().copied().collect();
        let mut out = Vec::new();
        for (index, child) in self.root.children.iter().enumerate() {
            if ids.contains(&child.id()) {
                out.push(Placement {
                    parent: ROOT,
                    index,
                    node: child.clone(),
                });
            } else if let Node::Group(layer) = child {
                layer.collect_deletions(&ids, keep, &mut out);
            }
        }
        out
    }

    /// 追記先のレイヤー。
    pub fn active_layer(&self) -> ObjectId {
        match self.group(self.active_layer) {
            Some(_) => self.active_layer,
            None => self.layers().next().map_or(ROOT, |layer| layer.id),
        }
    }

    /// キャンバス座標の節を、追記先のレイヤーの末尾へ並べて置くときの居場所。
    ///
    /// 作図の確定やペーストのように、一度にいくつも足すときに使う。並べた順に添字を振り、
    /// レイヤーが変換を持っていればその内側の座標へ移す。ドキュメントは変えない。
    pub fn append_placements(&self, nodes: Vec<Node>) -> Vec<Placement> {
        self.append_placements_to(self.active_layer(), nodes)
    }

    /// [`Document::append_placements`] と同じだが、行き先のレイヤーを選ぶ (`:tolayer`)。
    pub fn append_placements_to(&self, parent: ObjectId, nodes: Vec<Node>) -> Vec<Placement> {
        let Some(layer) = self.group(parent) else {
            return Vec::new();
        };
        let start = layer.children.len();
        let inverse = (!layer.transform.is_identity()).then(|| layer.transform.affine().inverse());
        nodes
            .into_iter()
            .enumerate()
            .map(|(offset, mut node)| {
                if let Some(inverse) = inverse {
                    node.transform_by(inverse);
                }
                Placement {
                    parent,
                    index: start + offset,
                    node,
                }
            })
            .collect()
    }

    /// 指定した居場所に差し込む。undo による復元で使う。
    pub fn insert_placement(&mut self, placement: &Placement) {
        let Some(parent) = self.group_mut(placement.parent) else {
            return;
        };
        let index = placement.index.min(parent.children.len());
        parent.children.insert(index, placement.node.clone());
        // レイヤーを足したら (`o` とその redo)、そこが今のレイヤーになる。
        if placement.parent == ROOT {
            self.active_layer = placement.node.id();
        }
    }

    /// ID の指す節を取り出す。
    pub fn take_by_id(&mut self, id: ObjectId) -> Option<Placement> {
        let (parent, index) = self.root.locate_mut(id)?;
        let node = parent.children.remove(index);
        let parent = parent.id;
        // 今のレイヤーが消えたら (`o` の undo)、その下のレイヤーへ戻る。
        if parent == ROOT && id == self.active_layer {
            let below = index
                .saturating_sub(1)
                .min(self.root.children.len().saturating_sub(1));
            if let Some(layer) = self.root.children.get(below) {
                self.active_layer = layer.id();
            }
        }
        Some(Placement {
            parent,
            index,
            node,
        })
    }

    /// 今のレイヤーを変える (`:layer`)。レイヤーでなければ何もせず `false`。
    pub fn set_active_layer(&mut self, id: ObjectId) -> bool {
        let found = self.is_layer(id);
        if found {
            self.active_layer = id;
        }
        found
    }

    /// レイヤーの名前・表示・ロック。レイヤーでなければ `None`。
    pub fn layer_state(&self, id: ObjectId) -> Option<LayerState> {
        let layer = self.layers().find(|layer| layer.id == id)?;
        Some(LayerState {
            name: layer.name.clone(),
            hidden: layer.hidden,
            locked: layer.locked,
        })
    }

    /// レイヤーの名前・表示・ロックを書き換える。履歴 (`CommandKind::Layer`) からだけ呼ぶ。
    pub fn set_layer_state(&mut self, id: ObjectId, state: &LayerState) {
        if !self.is_layer(id) {
            return;
        }
        if let Some(layer) = self.group_mut(id) {
            layer.name.clone_from(&state.name);
            layer.hidden = state.hidden;
            layer.locked = state.locked;
        }
    }

    /// 節が入っているレイヤー (レイヤーそのものならそれ自身)。
    pub fn layer_of(&self, id: ObjectId) -> Option<ObjectId> {
        if self.is_layer(id) {
            return Some(id);
        }
        self.chain(id)?.first().copied()
    }

    /// 今のレイヤーのすぐ上に新しいレイヤーを置くときの居場所 (`o`)。名前は `layerN` のうち
    /// 使われていない最小の N。ドキュメントは変えない。
    pub fn new_layer_placement(&mut self) -> Placement {
        let active = self.active_layer();
        let index = self
            .layers()
            .position(|layer| layer.id == active)
            .map_or(0, |at| at + 1);
        let names: HashSet<String> = self.layers().filter_map(|l| l.name.clone()).collect();
        let name = (0..)
            .map(|n| format!("layer{n}"))
            .find(|name| !names.contains(name))
            .unwrap_or_default();
        Placement {
            parent: ROOT,
            index,
            node: Node::Group(self.new_layer(name)),
        }
    }

    /// 同じ ID のオブジェクトを丸ごと差し替える。並び順は変えない。
    ///
    /// 形は自分の座標系で渡す。テストで中身を書き換えるのに使う。
    #[cfg(test)]
    pub fn replace_object(&mut self, source: &Object) {
        if let Some((parent, index)) = self.root.locate_mut(source.id)
            && let Node::Object(object) = &mut parent.children[index]
        {
            *object = source.clone();
        }
    }

    /// 同じ ID の節 (オブジェクトかグループ) を丸ごと差し替える。並び順は変えない。
    ///
    /// 変形とスタイルの変更はこれで行う (履歴の `Replace`)。グループは子ごと差し替わる。
    pub fn replace_node(&mut self, source: &Node) {
        if let Some((parent, index)) = self.root.locate_mut(source.id()) {
            parent.children[index] = source.clone();
        }
    }

    /// ID の指す節。形は自分の座標系のまま。
    pub fn node(&self, id: ObjectId) -> Option<&Node> {
        let (parent, index, _) = self.root.locate(id, Affine::IDENTITY)?;
        Some(&parent.children[index])
    }

    /// 節の親の座標系からキャンバス座標への変換。
    pub fn parent_world(&self, id: ObjectId) -> Option<Affine> {
        self.root
            .locate(id, Affine::IDENTITY)
            .map(|(_, _, world)| world)
    }

    /// 節を囲むグループを、内側 (親) から外側へ。レイヤーと根は含めない。
    pub fn enclosing_groups(&self, id: ObjectId) -> Vec<ObjectId> {
        let mut chain = self.chain(id).unwrap_or_default();
        // 根から並んでいるので、先頭のレイヤーを落として裏返す。
        if !chain.is_empty() {
            chain.remove(0);
        }
        chain.reverse();
        chain
    }

    /// 根の子 (レイヤー) から親までの祖先の ID。根は含めない。無い ID なら `None`。
    fn chain(&self, id: ObjectId) -> Option<Vec<ObjectId>> {
        fn walk(group: &Group, id: ObjectId, path: &mut Vec<ObjectId>) -> bool {
            for child in &group.children {
                if child.id() == id {
                    return true;
                }
                if let Node::Group(inner) = child {
                    path.push(inner.id);
                    if walk(inner, id, path) {
                        return true;
                    }
                    path.pop();
                }
            }
            false
        }
        let mut path = Vec::new();
        walk(&self.root, id, &mut path).then_some(path)
    }

    /// 根の直下にあるか (レイヤーか)。
    pub fn is_layer(&self, id: ObjectId) -> bool {
        self.layers().any(|layer| layer.id == id)
    }

    /// `ids` のうち、祖先が同じ集合に入っていないものだけを z順に。グループとその中身を
    /// 一緒に選んでいたら、グループだけを残す (中身はグループに付いてくる)。
    pub fn outermost(&self, ids: &[ObjectId]) -> Vec<ObjectId> {
        let wanted: HashSet<ObjectId> = ids.iter().copied().collect();
        self.in_z_order(ids)
            .into_iter()
            .filter(|&id| {
                self.chain(id)
                    .is_some_and(|chain| !chain.iter().any(|a| wanted.contains(a)))
            })
            .collect()
    }

    /// 節の下にある葉を z順に (葉ならそれ自身)。キャンバス座標への変換が付いてくる。
    pub fn leaves_in(&self, id: ObjectId) -> Leaves<'_> {
        match self.root.locate(id, Affine::IDENTITY) {
            Some((parent, index, world)) => Leaves {
                nodes: parent.children[index..=index].iter(),
                world: World::from_affine(world),
                outer: Vec::new(),
                skip: LayerSkip::Nothing,
                layer: self.layer_of(id),
                from_root: false,
            },
            None => Leaves {
                nodes: [].iter(),
                world: World::IDENTITY,
                outer: Vec::new(),
                skip: LayerSkip::Nothing,
                layer: None,
                from_root: false,
            },
        }
    }

    /// 節のキャンバス座標の外接矩形。グループは中の葉すべてを囲む。葉が無ければ `None`。
    pub fn bounding_box(&self, id: ObjectId) -> Option<Rect> {
        self.leaves_in(id)
            .map(|leaf| leaf.bounding_box())
            .reduce(|a, b| a.union(b))
    }

    /// `ids` を、それらの共通の親の中で新しいグループに束ねるときの居場所 (`:group` と作図の
    /// まとめ / §4.2 §4.4)。
    ///
    /// 返すのは「取り除く居場所」と「新しいグループを入れる居場所」。グループの中から
    /// 抜いたものは、共通の親から見た座標へ変換を焼き込んで持ち直す (剛体なので図形のまま)。
    /// 新しいグループは、束ねるもののうち最も上 (z順で最後) のものがあった位置に入る。
    /// 抜いたせいで空になるグループは消える。共通の親がレイヤーより上 (レイヤーをまたぐ)
    /// ならエラー。
    pub fn grouping(
        &mut self,
        ids: &[ObjectId],
    ) -> Result<(Vec<Placement>, Placement), &'static str> {
        let members = self.outermost(ids);
        let Some(&top) = members.last() else {
            return Err("nothing to group");
        };
        let chains: Vec<Vec<ObjectId>> = members
            .iter()
            .map(|&id| self.chain(id).unwrap_or_default())
            .collect();
        // 根からの祖先の列の、共通の頭。最後の要素が共通の親。
        let common = chains.iter().skip(1).fold(chains[0].len(), |len, chain| {
            chain
                .iter()
                .zip(&chains[0])
                .take(len)
                .take_while(|(a, b)| a == b)
                .count()
        });
        if common == 0 {
            return Err("cannot group across layers");
        }
        let parent = chains[0][common - 1];
        let parent_world = self.parent_world(parent).unwrap_or(Affine::IDENTITY)
            * self
                .group(parent)
                .map_or(Affine::IDENTITY, |g| g.transform.affine());
        let to_parent = parent_world.inverse();

        // 束ねるものを、共通の親の座標で持ち直す。
        let mut children = Vec::with_capacity(members.len());
        for &id in &members {
            let mut node = self.node(id).ok_or("nothing to group")?.clone();
            let world = self.parent_world(id).unwrap_or(Affine::IDENTITY);
            let relative = to_parent * world;
            if !World::from_affine(relative).is_near_identity() {
                node.transform_by(relative);
            }
            children.push(node);
        }

        let removals = self.placements_for_removal(&members, parent);
        // 最も上のものの、共通の親の直下での祖先 (またはそれ自身) の位置。
        let top_chain = self.chain(top).unwrap_or_default();
        let top_item = top_chain.get(common).copied().unwrap_or(top);
        let (_, top_index) = self.location(top_item).ok_or("nothing to group")?;
        let removed: HashSet<usize> = removals
            .iter()
            .filter(|p| p.parent == parent)
            .map(|p| p.index)
            .collect();
        let index = (0..=top_index).filter(|i| !removed.contains(i)).count();

        let mut group = self.new_group(Rigid::IDENTITY);
        group.children = children;
        Ok((
            removals,
            Placement {
                parent,
                index,
                node: Node::Group(group),
            },
        ))
    }

    /// グループをほどくときの居場所 (`:ungroup` / §4.4)。
    ///
    /// 返すのは「グループの居場所」と「子を親へ戻す居場所」。子はグループのあった位置に、
    /// 並びを保って入る。グループの変換は子へ渡す (中のグループは変換を合成し、葉は形へ
    /// 焼き込む。剛体なので図形のまま)。図形は画面の上で動かない。レイヤーやグループでない
    /// ものなら `None`。
    pub fn ungrouping(&self, id: ObjectId) -> Option<(Placement, Vec<Placement>)> {
        if self.is_layer(id) {
            return None;
        }
        let (parent, index) = self.location(id)?;
        let Node::Group(group) = self.node(id)? else {
            return None;
        };
        let affine = group.transform.affine();
        let children = group
            .children
            .iter()
            .enumerate()
            .map(|(offset, child)| {
                let mut child = child.clone();
                if !group.transform.is_identity() {
                    child.transform_by(affine);
                }
                Placement {
                    parent,
                    index: index + offset,
                    node: child,
                }
            })
            .collect();
        Some((
            Placement {
                parent,
                index,
                node: Node::Group(group.clone()),
            },
            children,
        ))
    }

    /// z順で n 番目の葉。テストで並びを読むのに使う。
    #[cfg(test)]
    pub fn nth_leaf(&self, n: usize) -> Option<&Object> {
        self.leaves().nth(n).map(|leaf| leaf.object)
    }

    /// 葉を z順に。形は自分の座標系のまま。テストで並びを読むのに使う。
    #[cfg(test)]
    pub fn objects(&self) -> impl Iterator<Item = &Object> {
        self.leaves().map(|leaf| leaf.object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Point;

    fn line_from(x: f64, y: f64) -> Shape {
        let mut path = BezPath::new();
        path.move_to(Point::new(x, y));
        path.line_to(Point::new(x + 40.0, y + 20.0));
        Shape::Path(path)
    }

    /// 末尾に1つ足す。
    fn push(document: &mut Document, x: f64, y: f64) -> ObjectId {
        let object = document.new_object(line_from(x, y), Style::default());
        let id = object.id;
        for placement in document.append_placements(vec![object.into()]) {
            document.insert_placement(&placement);
        }
        id
    }

    #[test]
    fn 既定のドキュメントはレイヤーを1枚持つ() {
        let doc = Document::default();
        assert_eq!(doc.layers().count(), 1);
        assert_eq!(doc.leaf_count(), 0);
    }

    #[test]
    fn idは生成順に振られる() {
        let mut doc = Document::default();
        let first = push(&mut doc, 0.0, 0.0);
        let second = push(&mut doc, 100.0, 0.0);
        assert!(first < second);
        assert_eq!(doc.leaf_count(), 2);
    }

    #[test]
    fn 差し替えは並び順を保つ() {
        let mut doc = Document::default();
        let ids: Vec<_> = [0.0, 100.0, 200.0]
            .iter()
            .map(|&x| push(&mut doc, x, 0.0))
            .collect();
        let mut changed = doc.object_by_id(ids[1]).unwrap().clone();
        changed.translate(Vec2::new(0.0, 50.0));
        doc.replace_object(&changed);
        assert_eq!(doc.nth_leaf(1).unwrap().id, ids[1]);
        assert_eq!(doc.nth_leaf(1).unwrap().bounding_box().y0, 50.0);
    }

    #[test]
    fn z順で引ける() {
        let mut doc = Document::default();
        let first = push(&mut doc, 0.0, 0.0);
        let second = push(&mut doc, 100.0, 0.0);
        assert_eq!(doc.nth_leaf(0).unwrap().id, first);
        assert_eq!(doc.nth_leaf(1).unwrap().id, second);
        assert!(doc.nth_leaf(2).is_none());
        assert_eq!(doc.next_leaf(None).unwrap().id(), first);
        assert_eq!(doc.next_leaf(Some(first)).unwrap().id(), second);
        assert!(doc.next_leaf(Some(second)).is_none());
        assert_eq!(doc.prev_leaf(None).unwrap().id(), second);
        assert_eq!(doc.prev_leaf(Some(second)).unwrap().id(), first);
        assert!(doc.prev_leaf(Some(first)).is_none());
    }

    #[test]
    fn 代表点はパスの始点() {
        let mut doc = Document::default();
        push(&mut doc, 100.0, 200.0); // (100,200)-(140,220)
        let object = doc.nth_leaf(0).unwrap();
        assert_eq!(object.anchor(), Point::new(100.0, 200.0));
        // 代表点は必ず図形の上にある
        assert!(object.distance_to(object.anchor()) < 1e-6);
    }

    #[test]
    fn 線までの距離を測れる() {
        let mut doc = Document::default();
        push(&mut doc, 0.0, 0.0);
        let object = doc.nth_leaf(0).unwrap();
        // 始点に重なっていれば 0
        assert!(object.distance_to(Point::ZERO) < 1e-6);
        // 線から離れた点
        assert!(object.distance_to(Point::new(0.0, 100.0)) > 50.0);
    }

    #[test]
    fn 取り出しと差し戻しで並び順が保たれる() {
        let mut doc = Document::default();
        let ids: Vec<_> = [0.0, 100.0, 200.0]
            .iter()
            .map(|&x| push(&mut doc, x, 0.0))
            .collect();

        let placement = doc.take_by_id(ids[1]).unwrap();
        assert_eq!(doc.leaf_count(), 2);
        assert_eq!(doc.nth_leaf(1).unwrap().id, ids[2]);

        doc.insert_placement(&placement);
        assert_eq!(doc.nth_leaf(1).unwrap().id, ids[1]);
        assert_eq!(doc.nth_leaf(2).unwrap().id, ids[2]);
    }

    #[test]
    fn 平行移動できる() {
        let mut object = Document::default().new_object(line_from(0.0, 0.0), Style::default());
        object.translate(Vec2::new(10.0, 20.0));
        assert_eq!(object.bounding_box().x0, 10.0);
        assert_eq!(object.bounding_box().y0, 20.0);
    }
}

#[cfg(test)]
mod tree_tests {
    //! 木 (M11): グループの変換、前順の z順、居場所。
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn line(from: Point, to: Point) -> Shape {
        let mut path = BezPath::new();
        path.move_to(from);
        path.line_to(to);
        Shape::Path(path)
    }

    /// layer0 = [a, g1 = [b, g2 = [c]], d]。g1 は (100, 0) へ平行移動して 90° 回してある。
    fn nested() -> (Document, [ObjectId; 6]) {
        let mut doc = Document::default();
        let mut layer = doc.new_layer("layer0");
        let a = doc.new_object(line(Point::ZERO, Point::new(8.0, 0.0)), Style::default());
        let b = doc.new_object(line(Point::ZERO, Point::new(16.0, 0.0)), Style::default());
        let c = doc.new_object(
            Shape::rect(Rect::new(8.0, 8.0, 24.0, 16.0)),
            Style::default(),
        );
        let d = doc.new_object(line(Point::ZERO, Point::new(0.0, 8.0)), Style::default());
        let mut g2 = doc.new_group(Rigid::IDENTITY);
        let mut g1 = doc.new_group(Rigid {
            angle: FRAC_PI_2,
            offset: Vec2::new(100.0, 0.0),
        });
        let ids = [a.id, b.id, c.id, d.id, g1.id, g2.id];
        g2.push(c);
        g1.push(b);
        g1.push(g2);
        layer.push(a);
        layer.push(g1);
        layer.push(d);
        doc.replace_layers(vec![layer]);
        (doc, ids)
    }

    fn close(p: Point, q: Point) -> bool {
        (p - q).hypot() < 1e-9
    }

    #[test]
    fn 葉は前順に並びグループは数えない() {
        let (doc, [a, b, c, d, ..]) = nested();
        let order: Vec<ObjectId> = doc.leaves().map(|leaf| leaf.id()).collect();
        assert_eq!(order, vec![a, b, c, d]);
        assert_eq!(doc.leaf_count(), 4);
    }

    #[test]
    fn 代表点と注目点はキャンバス座標で返る() {
        let (doc, [_, b, c, ..]) = nested();
        // b の始点 (0,0) は g1 の変換で (100, 0) へ、終点 (16, 0) は (100, 16) へ。
        let leaf = doc.leaf(b).unwrap();
        assert!(close(leaf.anchor(), Point::new(100.0, 0.0)));
        assert!(close(leaf.snap_points()[1], Point::new(100.0, 16.0)));
        // 矩形の左上 (8, 8) は (92, 8) へ。外接矩形もキャンバス座標。
        let leaf = doc.leaf(c).unwrap();
        assert!(close(leaf.anchor(), Point::new(92.0, 8.0)));
        let b = leaf.bounding_box();
        assert!(
            (b.x0 - 84.0).abs() < 1e-9 && (b.y0 - 8.0).abs() < 1e-9,
            "{b:?}"
        );
        assert!(
            (b.x1 - 92.0).abs() < 1e-9 && (b.y1 - 24.0).abs() < 1e-9,
            "{b:?}"
        );
    }

    #[test]
    fn 当たり判定はカーソルを内側の座標へ移して測る() {
        let (doc, [_, b, ..]) = nested();
        let leaf = doc.leaf(b).unwrap();
        // キャンバスでは b は (100, 0)-(100, 16) の縦線。
        assert!(
            leaf.object
                .distance_to(leaf.to_local(Point::new(100.0, 8.0)))
                < 1e-6
        );
        assert!(
            (leaf
                .object
                .distance_to(leaf.to_local(Point::new(108.0, 8.0)))
                - 8.0)
                .abs()
                < 1e-6
        );
        let crossing = Line::new(
            leaf.to_local(Point::new(90.0, 8.0)),
            leaf.to_local(Point::new(110.0, 8.0)),
        );
        assert!(leaf.object.distance_to_line(crossing) < 1e-6);
        // 回す前の位置 (横線) には当たらない。
        assert!(leaf.object.distance_to(leaf.to_local(Point::new(8.0, 0.0))) > 50.0);
    }

    #[test]
    fn 次と前の葉はグループをまたいで辿る() {
        let (doc, [a, b, c, d, ..]) = nested();
        assert_eq!(doc.next_leaf(Some(a)).unwrap().id(), b);
        assert_eq!(doc.next_leaf(Some(c)).unwrap().id(), d);
        assert_eq!(doc.prev_leaf(Some(d)).unwrap().id(), c);
        assert_eq!(doc.prev_leaf(Some(b)).unwrap().id(), a);
    }

    #[test]
    fn z順はグループも前順で並べる() {
        let (doc, [a, b, c, d, g1, g2]) = nested();
        assert_eq!(doc.in_z_order(&[d, g2, a, c, g1, d]), vec![a, g1, g2, c, d]);
        assert_eq!(doc.in_z_order(&[b, ObjectId(9999)]), vec![b]);
    }

    #[test]
    fn 居場所は親のidと親の中の位置() {
        let (doc, [a, b, c, _, g1, g2]) = nested();
        let layer = doc.layers().next().unwrap().id;
        assert_eq!(doc.location(a), Some((layer, 0)));
        assert_eq!(doc.location(g1), Some((layer, 1)));
        assert_eq!(doc.location(b), Some((g1, 0)));
        assert_eq!(doc.location(c), Some((g2, 0)));
        assert_eq!(doc.location(layer), Some((ROOT, 0)));
        assert_eq!(doc.child_count(g1), 2);
    }

    #[test]
    fn 子がすべて消えるグループはグループごと消す() {
        let (doc, [_, b, c, _, g1, g2]) = nested();
        // c だけ消すと g2 が空になるので g2 ごと。
        let ids: Vec<ObjectId> = doc
            .placements_for_delete(&[c])
            .iter()
            .map(|p| p.node.id())
            .collect();
        assert_eq!(ids, vec![g2]);
        // b と c を消すと g1 が空になる。
        let placements = doc.placements_for_delete(&[b, c]);
        assert_eq!(placements.len(), 1);
        assert_eq!(placements[0].node.id(), g1);
        // レイヤーは空になっても残す。
        let all: Vec<ObjectId> = doc.leaves().map(|leaf| leaf.id()).collect();
        let placements = doc.placements_for_delete(&all);
        assert!(placements.iter().all(|p| p.parent != ROOT));
    }

    #[test]
    fn キャンバス座標で持ち直すと変換が焼き込まれる() {
        let (doc, [_, _, c, _, _, g2]) = nested();
        // 剛体変換なので矩形は矩形のまま。
        let Some(Node::Object(object)) = doc.canvas_node(c) else {
            panic!("葉のはず");
        };
        let Shape::Rect(rect) = object.shape else {
            panic!("矩形のまま");
        };
        assert!(close(object.anchor(), Point::new(92.0, 8.0)), "{rect:?}");
        // グループは変換を持ち替えるだけで、子は触らない。
        let Some(Node::Group(group)) = doc.canvas_node(g2) else {
            panic!("グループのはず");
        };
        assert!((group.transform.angle - FRAC_PI_2).abs() < 1e-12);
        assert!(matches!(&group.children[0], Node::Object(o) if o.id == c));
    }

    #[test]
    fn 剛体と残りに分ける() {
        let affine = Affine::translate((10.0, 20.0)) * Affine::rotate(0.5) * Affine::scale(2.0);
        let (rigid, rest) = Rigid::split(affine);
        assert!((rigid.angle - 0.5).abs() < 1e-12);
        assert!((rigid.offset - Vec2::new(10.0, 20.0)).hypot() < 1e-12);
        let back = rigid.affine() * rest;
        for (x, y) in back.as_coeffs().iter().zip(affine.as_coeffs()) {
            assert!((x - y).abs() < 1e-9);
        }
        // 剛体変換なら残りはちょうど恒等変換。
        let (_, rest) = Rigid::split(Affine::translate((3.0, 4.0)) * Affine::rotate(1.1));
        assert_eq!(rest, Affine::IDENTITY);
    }

    #[test]
    fn グループを拡大すると子へ焼き込み剛体の部分だけ持つ() {
        let (doc, [.., g1, _]) = nested();
        let mut node = doc.canvas_node(g1).unwrap();
        node.transform_by(Affine::scale(2.0));
        let Node::Group(group) = &node else {
            panic!("グループのはず")
        };
        assert!((group.transform.angle - FRAC_PI_2).abs() < 1e-12);
        assert!((group.transform.offset - Vec2::new(200.0, 0.0)).hypot() < 1e-9);
        // b (長さ16) は長さ32になる。
        let Node::Object(b) = &group.children[0] else {
            panic!()
        };
        assert!((b.bounding_box().width() - 32.0).abs() < 1e-9);
        // 代表点はキャンバスで (200, 0)。
        assert!(close(
            node.anchor(Affine::IDENTITY).unwrap(),
            Point::new(200.0, 0.0)
        ));
    }
}

#[cfg(test)]
mod rotated_rect_tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn rect() -> RotatedRect {
        RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), 0.0)
    }

    #[test]
    fn 回転しても矩形のまま保つ() {
        let r = rect();
        let turned = r
            .transformed(Affine::rotate_about(0.5, r.center()))
            .expect("回転では降格しない");
        assert!((turned.rotation - 0.5).abs() < 1e-9);
        assert!((turned.rect.width() - 80.0).abs() < 1e-9);
        assert!((turned.rect.height() - 40.0).abs() < 1e-9);
        assert!((turned.center() - r.center()).hypot() < 1e-9);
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
    fn 鏡映しても矩形のまま保つ() {
        for rotation in [0.0_f64, 0.5, -1.2] {
            let r = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), rotation);
            let flip = Affine::translate(r.center().to_vec2())
                * Affine::scale_non_uniform(-1.0, 1.0)
                * Affine::translate(-r.center().to_vec2());
            let flipped = r.transformed(flip).expect("鏡映では降格しない");
            // 角の集合が、元の角を鏡に映したものと一致する。
            let mut expected: Vec<Point> = r.corners().iter().map(|&p| flip * p).collect();
            let mut actual = flipped.corners().to_vec();
            let key = |p: &Point| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
            expected.sort_by_key(key);
            actual.sort_by_key(key);
            for (a, e) in actual.iter().zip(&expected) {
                assert!((*a - *e).hypot() < 1e-9, "rot={rotation}: {a:?} / {e:?}");
            }
            assert!(flipped.rect.width() > 0.0 && flipped.rect.height() > 0.0);
        }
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

#[cfg(test)]
mod anchor_tests {
    use super::*;

    /// 式で出した代表点が、輪郭パスの始点と一致すること。
    ///
    /// 図形の種類や回転を足したときに式が合わなくなっても、ここで気付ける。
    fn assert_matches_path_start(shape: Shape) {
        let object = Object {
            id: ObjectId(0),
            shape: shape.clone(),
            style: Style::default(),
        };
        let Some(PathEl::MoveTo(start)) = shape.to_path().elements().first().copied() else {
            panic!("輪郭パスが MoveTo で始まっていない: {shape:?}");
        };
        let anchor = object.anchor();
        assert!(
            (anchor - start).hypot() < 1e-9,
            "{shape:?}: 式 {anchor:?} / パスの始点 {start:?}"
        );
        // 代表点は必ず輪郭の上にある。ここが崩れると `w` の着地先で編集が空振りする。
        assert!(
            object.distance_to(anchor) < 1e-6,
            "{shape:?}: 輪郭から離れている"
        );
    }

    #[test]
    fn 矩形の代表点は輪郭パスの始点と一致する() {
        for rotation in [0.0_f64, 0.3, 1.2, -0.8, std::f64::consts::PI] {
            assert_matches_path_start(Shape::Rect(RotatedRect::new(
                Rect::new(80.0, 80.0, 160.0, 120.0),
                rotation,
            )));
        }
    }

    #[test]
    fn 楕円の代表点は輪郭パスの始点と一致する() {
        for rotation in [0.0_f64, 0.3, 1.2, -0.8, std::f64::consts::PI] {
            assert_matches_path_start(Shape::Ellipse(Ellipse::new(
                Point::new(544.0, 344.0),
                Vec2::new(48.0, 32.0),
                rotation,
            )));
        }
    }

    fn object(shape: Shape) -> Object {
        Object {
            id: ObjectId(0),
            shape,
            style: Style::default(),
        }
    }

    #[test]
    fn 矩形の末尾は代表点の対角で輪郭の上にある() {
        for rotation in [0.0_f64, 0.3, 1.2, -0.8, std::f64::consts::PI] {
            let rect = RotatedRect::new(Rect::new(80.0, 80.0, 160.0, 120.0), rotation);
            let object = object(Shape::Rect(rect));
            let (anchor, end) = (object.anchor(), object.end_point());
            assert!(
                (anchor.midpoint(end) - rect.center()).hypot() < 1e-9,
                "回転 {rotation}: 代表点 {anchor:?} と末尾 {end:?} が対角にない"
            );
            assert!(
                object.distance_to(end) < 1e-6,
                "回転 {rotation}: 輪郭から離れている"
            );
        }
    }

    #[test]
    fn 楕円の末尾は代表点の反対側で輪郭の上にある() {
        for rotation in [0.0_f64, 0.3, 1.2, -0.8, std::f64::consts::PI] {
            let center = Point::new(544.0, 344.0);
            let object = object(Shape::Ellipse(Ellipse::new(
                center,
                Vec2::new(48.0, 32.0),
                rotation,
            )));
            let (anchor, end) = (object.anchor(), object.end_point());
            assert!(
                (anchor.midpoint(end) - center).hypot() < 1e-9,
                "回転 {rotation}: 代表点 {anchor:?} と末尾 {end:?} が中心を挟んでいない"
            );
            assert!(
                object.distance_to(end) < 1e-6,
                "回転 {rotation}: 輪郭から離れている"
            );
        }
    }

    #[test]
    fn パスの末尾は最後の頂点() {
        let mut path = BezPath::new();
        path.move_to(Point::new(8.0, 16.0));
        path.line_to(Point::new(24.0, 16.0));
        path.curve_to(
            Point::new(30.0, 20.0),
            Point::new(30.0, 30.0),
            Point::new(24.0, 40.0),
        );
        assert_eq!(
            object(Shape::Path(path.clone())).end_point(),
            Point::new(24.0, 40.0)
        );
        // 閉じたパスでは閉じる直前の頂点
        path.close_path();
        assert_eq!(
            object(Shape::Path(path)).end_point(),
            Point::new(24.0, 40.0)
        );
    }

    #[test]
    fn パスの代表点は最初の頂点() {
        let mut path = BezPath::new();
        path.move_to(Point::new(8.0, 16.0));
        path.line_to(Point::new(24.0, 16.0));
        assert_matches_path_start(Shape::Path(path));
    }
}

#[cfg(test)]
mod snap_point_tests {
    use super::*;

    fn object(shape: Shape) -> Object {
        Object {
            id: ObjectId(0),
            shape,
            style: Style::default(),
        }
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-9
    }

    #[test]
    fn パスは頂点のあとに各線分の中点() {
        let mut path = BezPath::new();
        path.move_to(Point::new(0.0, 0.0));
        path.line_to(Point::new(16.0, 0.0));
        path.line_to(Point::new(16.0, 8.0));
        assert_eq!(
            object(Shape::Path(path)).snap_points(),
            vec![
                Point::new(0.0, 0.0),
                Point::new(16.0, 0.0),
                Point::new(16.0, 8.0),
                Point::new(8.0, 0.0),
                Point::new(16.0, 4.0),
            ]
        );
    }

    #[test]
    fn 閉じたパスは閉じる辺の中点も数え始点を重ねない() {
        let mut path = BezPath::new();
        path.move_to(Point::new(0.0, 0.0));
        path.line_to(Point::new(16.0, 0.0));
        path.line_to(Point::new(16.0, 16.0));
        path.close_path();
        let points = object(Shape::Path(path)).snap_points();
        assert_eq!(points.len(), 6, "{points:?}");
        assert!(points.contains(&Point::new(8.0, 8.0)), "閉じる辺の中点");
    }

    #[test]
    fn 矩形は角と辺の中点と中心() {
        let points = object(Shape::rect(Rect::new(0.0, 0.0, 32.0, 16.0))).snap_points();
        assert_eq!(
            points,
            vec![
                Point::new(0.0, 0.0),
                Point::new(32.0, 0.0),
                Point::new(32.0, 16.0),
                Point::new(0.0, 16.0),
                Point::new(16.0, 0.0),
                Point::new(32.0, 8.0),
                Point::new(16.0, 16.0),
                Point::new(0.0, 8.0),
                Point::new(16.0, 8.0),
            ]
        );
    }

    #[test]
    fn 回転した矩形の注目点は回転後の位置() {
        let rect = RotatedRect::new(Rect::new(0.0, 0.0, 32.0, 16.0), 0.5);
        let object = object(Shape::Rect(rect));
        let points = object.snap_points();
        for (point, expected) in points.iter().zip(rect.corners()) {
            assert!(close(*point, expected));
        }
        // 角と辺の中点は輪郭の上、中心は回しても動かない
        for point in &points[..8] {
            assert!(object.distance_to(*point) < 1e-6, "{point:?}");
        }
        assert!(close(points[8], Point::new(16.0, 8.0)));
    }

    #[test]
    fn 楕円は四分点と中心で回転に追従する() {
        for rotation in [0.0_f64, 0.4, -1.1] {
            let ellipse = Ellipse::new(Point::new(100.0, 80.0), Vec2::new(40.0, 24.0), rotation);
            let object = object(Shape::Ellipse(ellipse));
            let points = object.snap_points();
            assert_eq!(points.len(), 5);
            for point in &points[..4] {
                assert!(object.distance_to(*point) < 0.2, "{rotation}: {point:?}");
            }
            assert!(close(points[4], Point::new(100.0, 80.0)));
            // 右の四分点は代表点と同じ (どちらも自分の軸の右端)
            assert!(close(points[0], object.anchor()), "{rotation}");
            // 右と左、下と上は中心について対称
            assert!(close(points[0].midpoint(points[2]), points[4]));
            assert!(close(points[1].midpoint(points[3]), points[4]));
        }
        // 回さなければ下は y が大きい側 (画面の下)
        let flat = object(Shape::Ellipse(Ellipse::new(
            Point::new(100.0, 80.0),
            Vec2::new(40.0, 24.0),
            0.0,
        )));
        assert!(close(flat.snap_points()[1], Point::new(100.0, 104.0)));
    }
}
