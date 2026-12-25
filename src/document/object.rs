//! 木の葉 [`Object`] と、その代表点・注目点・距離。どれも自分の座標系で測る。

use kurbo::{Affine, Line, ParamCurve as _, ParamCurveNearest as _, PathEl, PathSeg};
use kurbo::{Point, Rect, Vec2};

use super::{Shape, Style};

/// オブジェクトの識別子。生成順に振る (§3.1)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub u64);

/// 木の葉。形は自分の座標系 (親のグループの内側) で持つ。
///
/// 幾何のメソッド (`anchor` `snap_points` `distance_to` など) も自分の座標系で受けて返す。
/// キャンバス座標で読むときは [`super::Leaf`] を通す。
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
    /// (キャンバス座標は [`super::Leaf::snap_points`])。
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
    /// ([`super::Leaf::to_local`])。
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

#[cfg(test)]
mod anchor_tests {
    use super::super::RotatedRect;
    use super::*;
    use kurbo::{BezPath, Ellipse};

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
    use super::super::RotatedRect;
    use super::*;
    use kurbo::{BezPath, Ellipse};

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
