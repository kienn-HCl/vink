//! ビューの状態 — ズームとパン (§4.1 の `zz` `zi` `zo`、§6)。
//!
//! キャンバス座標と画面座標の対応を1箇所に集める。描画側は画面へ写す変換を、
//! エディタ側は `H` `M` `L` のために「いまどこが見えているか」を、同じ式から得る。

use kurbo::{Affine, Point, Rect, Size, Vec2};

/// `zi` `zo` 1押しぶんの倍率 (§4.1)。
const ZOOM_STEP: f64 = 1.25;
/// 表示倍率の下限と上限 (§4.1)。
const ZOOM_MIN: f64 = 0.1;
const ZOOM_MAX: f64 = 32.0;

/// ウィンドウを与えられていないときの表示領域。既定のキャンバスと同じ大きさにしてある。
///
/// これがあるおかげで、ウィンドウを開かないテストでも「キャンバス全体が見えている」
/// という素直な初期状態から始められる。
const DEFAULT_AREA: Size = Size::new(800.0, 600.0);

/// 表示領域とキャンバスの対応。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// 表示倍率。1.0 が等倍 (§4.1)。
    zoom: f64,
    /// 表示領域の中央に来るキャンバス座標。
    center: Point,
    /// 表示領域の大きさ (物理px)。ウィンドウの都合なので外から与える。
    area: Size,
    /// DPI 倍率。
    dpi: f64,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            center: Point::new(DEFAULT_AREA.width / 2.0, DEFAULT_AREA.height / 2.0),
            area: DEFAULT_AREA,
            dpi: 1.0,
        }
    }
}

impl View {
    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    /// キャンバスの1単位が画面で占める長さ。DPI と表示倍率の積。
    pub fn scale(&self) -> f64 {
        self.dpi * self.zoom
    }

    /// 表示領域の大きさと DPI を与える。ウィンドウのサイズが変わるたびに呼ぶ。
    pub fn set_area(&mut self, area: Size, dpi: f64, canvas: Size) {
        self.area = area;
        self.dpi = if dpi > 0.0 { dpi } else { 1.0 };
        self.clamp(canvas);
    }

    /// キャンバス座標での可視範囲。
    pub fn visible(&self) -> Rect {
        let scale = self.scale();
        Rect::from_center_size(
            self.center,
            Size::new(self.area.width / scale, self.area.height / scale),
        )
    }

    /// 画面上のキャンバス原点。グリッド線が半端な位置に来てぼやけないよう整数に丸める。
    pub fn origin(&self) -> Point {
        let scale = self.scale();
        Point::new(
            (self.area.width / 2.0 - self.center.x * scale).round(),
            (self.area.height / 2.0 - self.center.y * scale).round(),
        )
    }

    pub fn to_screen(self, p: Point) -> Point {
        let origin = self.origin();
        let scale = self.scale();
        Point::new(origin.x + p.x * scale, origin.y + p.y * scale)
    }

    /// 画面座標からキャンバス座標へ。`to_screen` の逆。
    pub fn to_canvas(self, p: Point) -> Point {
        let origin = self.origin();
        let scale = self.scale();
        Point::new((p.x - origin.x) / scale, (p.y - origin.y) / scale)
    }

    /// キャンバス座標で組んだ図形をそのまま渡すための変換。
    /// 線幅もこの倍率で拡大されるので、ズームすると線も太くなる。
    pub fn affine(&self) -> Affine {
        let origin = self.origin();
        Affine::translate((origin.x, origin.y)) * Affine::scale(self.scale())
    }

    /// 絵を画面上で `delta` (物理px) だけ動かす。正の x で右へ、正の y で下へ。
    ///
    /// 絵を右へ動かすと、中央が指すキャンバス座標はその分だけ左へ移る。
    pub fn pan_by(&mut self, delta: Vec2, canvas: Size) {
        let scale = self.scale();
        self.center = Point::new(
            self.center.x - delta.x / scale,
            self.center.y - delta.y / scale,
        );
        self.clamp(canvas);
    }

    /// `zz` — その点を表示領域の中央に置く。
    pub fn center_on(&mut self, p: Point, canvas: Size) {
        self.center = p;
        self.clamp(canvas);
    }

    /// `zi` `zo` — 倍率を段数ぶん変える。`focus` は画面上の位置が動かない点。
    ///
    /// 固定点をカーソルに取ると、ズームしても手元が逃げない (§9)。
    pub fn zoom_by(&mut self, steps: i32, focus: Point, canvas: Size) {
        let before = self.zoom;
        self.zoom = (self.zoom * ZOOM_STEP.powi(steps)).clamp(ZOOM_MIN, ZOOM_MAX);
        // 固定点の画面位置 (focus - center) * zoom を保つよう中央をずらす。
        let ratio = before / self.zoom;
        self.center = focus + (self.center - focus) * ratio;
        self.clamp(canvas);
    }

    /// カーソルが見えているようにする。外に出ていたら最小限だけ動かす。
    ///
    /// vim が行送りでカーソルを画面内に留めるのと同じ役目。`margin` は端に貼り付かせない
    /// ための余白で、グリッド幅を渡す想定。
    pub fn follow(&mut self, cursor: Point, margin: f64, canvas: Size) {
        let visible = self.visible();
        self.center = Point::new(
            follow_axis(self.center.x, visible.width(), cursor.x, margin),
            follow_axis(self.center.y, visible.height(), cursor.y, margin),
        );
        self.clamp(canvas);
    }

    /// 可視範囲がキャンバスから外れないようにする。
    ///
    /// キャンバスより広く見えている軸では中央に置く。今まで通り、ウィンドウが
    /// キャンバスより大きいときは中央に浮かぶ。
    fn clamp(&mut self, canvas: Size) {
        let visible = self.visible();
        self.center = Point::new(
            clamp_axis(self.center.x, visible.width(), canvas.width),
            clamp_axis(self.center.y, visible.height(), canvas.height),
        );
    }
}

/// カーソルが可視範囲の内側 (端から `margin` 内側) に入る最小の中央位置。
fn follow_axis(center: f64, visible: f64, cursor: f64, margin: f64) -> f64 {
    // 余白が可視範囲に対して大きすぎると条件が矛盾するので、先に抑える。
    let margin = margin.min(visible / 4.0).max(0.0);
    let low = cursor - visible / 2.0 + margin;
    let high = cursor + visible / 2.0 - margin;
    center.clamp(low, high)
}

/// 可視範囲がキャンバスの内側に収まる中央位置。収まらない広さなら中央に置く。
fn clamp_axis(center: f64, visible: f64, canvas: f64) -> f64 {
    if visible >= canvas {
        canvas / 2.0
    } else {
        center.clamp(visible / 2.0, canvas - visible / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: Size = Size::new(800.0, 600.0);

    fn view() -> View {
        let mut view = View::default();
        view.set_area(CANVAS, 1.0, CANVAS);
        view
    }

    #[test]
    fn 等倍ではキャンバス全体が中央に見える() {
        let view = view();
        assert_eq!(view.visible(), CANVAS.to_rect());
        assert_eq!(view.origin(), Point::ZERO);
    }

    #[test]
    fn ウィンドウがキャンバスより大きければ中央に浮かぶ() {
        let mut view = View::default();
        view.set_area(Size::new(900.0, 700.0), 1.0, CANVAS);
        assert_eq!(view.origin(), Point::new(50.0, 50.0));
    }

    #[test]
    fn ズームの固定点は画面上で動かない() {
        let mut view = view();
        let focus = Point::new(200.0, 150.0);
        let before = view.to_screen(focus);
        view.zoom_by(1, focus, CANVAS);
        assert_eq!(view.zoom(), 1.25);
        let after = view.to_screen(focus);
        // 原点を整数に丸めているぶんだけずれる。
        assert!((after - before).hypot() <= 1.0, "{before:?} -> {after:?}");
    }

    #[test]
    fn ズームは範囲で頭打ちになる() {
        let mut view = view();
        view.zoom_by(100, Point::new(400.0, 300.0), CANVAS);
        assert_eq!(view.zoom(), ZOOM_MAX);
        view.zoom_by(-100, Point::new(400.0, 300.0), CANVAS);
        assert_eq!(view.zoom(), ZOOM_MIN);
    }

    #[test]
    fn 拡大するとキャンバスの外は見ない() {
        let mut view = view();
        view.zoom_by(4, Point::new(0.0, 0.0), CANVAS);
        let visible = view.visible();
        assert!(
            visible.x0 >= -0.001 && visible.y0 >= -0.001,
            "左上を越えている: {visible:?}"
        );
        view.center_on(Point::new(800.0, 600.0), CANVAS);
        let visible = view.visible();
        assert!(
            visible.x1 <= 800.001 && visible.y1 <= 600.001,
            "右下を越えている: {visible:?}"
        );
    }

    #[test]
    fn カーソルが外に出たら最小限だけ追う() {
        let mut view = view();
        view.zoom_by(4, Point::new(400.0, 300.0), CANVAS);
        let before = view.visible();
        let cursor = Point::new(before.x1 + 50.0, before.center().y);
        view.follow(cursor, 16.0, CANVAS);
        let after = view.visible();
        assert!(after.contains(cursor), "追えていない: {after:?}");
        assert_eq!(after.y0, before.y0, "動かす必要のない軸は動かさない");
        // 余白ぶんだけ内側に入れて止まる。行き過ぎない。
        assert!(
            (after.x1 - cursor.x - 16.0).abs() < 0.001,
            "行き過ぎている: {after:?}"
        );
    }

    #[test]
    fn 見えているカーソルでは動かない() {
        let mut view = view();
        view.zoom_by(4, Point::new(400.0, 300.0), CANVAS);
        let before = view.visible();
        view.follow(before.center(), 16.0, CANVAS);
        assert_eq!(view.visible(), before);
    }

    #[test]
    fn dpiの倍率が可視範囲と縮尺に効く() {
        let mut view = view();
        view.set_area(CANVAS, 2.0, CANVAS);
        assert_eq!(view.scale(), 2.0);
        assert_eq!(view.zoom(), 1.0);
        assert_eq!(view.visible(), Rect::new(200.0, 150.0, 600.0, 450.0));
        view.set_area(CANVAS, 0.0, CANVAS);
        assert_eq!(view.scale(), 1.0);
    }

    #[test]
    fn アフィン変換と画面座標が同じ点へ写す() {
        let mut view = view();
        view.set_area(CANVAS, 2.0, CANVAS);
        view.zoom_by(1, Point::new(200.0, 150.0), CANVAS);
        assert_ne!(view.origin(), Point::ZERO);
        let affine = view.affine();
        let points = [
            Point::new(0.0, 0.0),
            Point::new(800.0, 0.0),
            Point::new(0.0, 600.0),
            Point::new(800.0, 600.0),
            Point::new(123.0, 456.0),
            Point::new(400.0, 300.0),
        ];
        for p in points {
            let by_affine = affine * p;
            let by_screen = view.to_screen(p);
            assert!(
                (by_affine - by_screen).hypot() <= 0.001,
                "{p:?}: {by_affine:?} != {by_screen:?}"
            );
        }
    }

    #[test]
    fn to_canvasはto_screenの逆() {
        let mut view = View::default();
        view.set_area(CANVAS, 2.0, CANVAS);
        view.zoom_by(2, Point::new(200.0, 150.0), CANVAS);
        for p in [
            Point::new(0.0, 0.0),
            Point::new(800.0, 600.0),
            Point::new(123.0, 456.0),
            Point::new(400.0, 300.0),
        ] {
            let back = view.to_canvas(view.to_screen(p));
            assert!((back - p).hypot() <= 0.001, "{p:?} が {back:?} に戻った");
        }
    }

    #[test]
    fn pan_byは絵を画面の向きへ動かす() {
        let mut view = view();
        view.zoom_by(4, Point::new(400.0, 300.0), CANVAS);
        let before = view.visible();
        let before_screen = view.to_screen(Point::new(400.0, 300.0));
        view.pan_by(Vec2::new(30.0, -20.0), CANVAS);
        let after = view.visible();
        let after_screen = view.to_screen(Point::new(400.0, 300.0));
        // 原点を整数に丸めるぶん、1px まではずれる。
        assert!((after_screen.x - before_screen.x - 30.0).abs() <= 1.0);
        assert!((after_screen.y - before_screen.y + 20.0).abs() <= 1.0);
        let scale = view.scale();
        assert!((after.center().x - (before.center().x - 30.0 / scale)).abs() < 1e-9);
        assert!((after.center().y - (before.center().y + 20.0 / scale)).abs() < 1e-9);
    }

    #[test]
    fn pan_byは物理pxをdpiと倍率で割る() {
        let mut view = View::default();
        view.set_area(CANVAS, 2.0, CANVAS);
        view.zoom_by(4, Point::new(400.0, 300.0), CANVAS);
        let before = view.visible().center();
        view.pan_by(Vec2::new(50.0, 0.0), CANVAS);
        let after = view.visible().center();
        assert!((after.x - (before.x - 50.0 / view.scale())).abs() < 1e-9);
    }

    #[test]
    fn pan_byはキャンバスの端で止まる() {
        let mut view = view();
        view.zoom_by(4, Point::new(400.0, 300.0), CANVAS);
        view.pan_by(Vec2::new(100_000.0, 100_000.0), CANVAS);
        let visible = view.visible();
        assert!(
            visible.x0.abs() < 0.001 && visible.y0.abs() < 0.001,
            "左上を越えている: {visible:?}"
        );
        view.pan_by(Vec2::new(-200_000.0, -200_000.0), CANVAS);
        let visible = view.visible();
        assert!(
            (visible.x1 - CANVAS.width).abs() < 0.001 && (visible.y1 - CANVAS.height).abs() < 0.001,
            "右下を越えている: {visible:?}"
        );
    }

    #[test]
    fn 余白が可視範囲より大きくても追従できる() {
        let mut view = view();
        view.zoom_by(4, Point::new(400.0, 300.0), CANVAS);
        let before = view.visible();
        let cursor = Point::new(700.0, 300.0);
        let margin = 500.0;
        assert!(margin > before.width() && margin > before.height());
        assert!(
            !before.contains(cursor),
            "{cursor:?} がすでに見えている: {before:?}"
        );
        view.follow(cursor, margin, CANVAS);
        let after = view.visible();
        assert!(after.contains(cursor), "追えていない: {after:?}");
    }
}
