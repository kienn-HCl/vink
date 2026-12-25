//! マウスのイベントをビュー操作へ直す状態機械 (§6)。
//!
//! ウィンドウを作らずに試せるよう、winit のイベントの解釈だけを持つ。
//! カーソルもドキュメントも知らず、パンの量かズームの段数だけを返す。

use kurbo::{Point, Vec2};
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::keyboard::ModifiersState;

/// ホイール1行の論理px。パンもズームも同じ長さを使う。
const LINE_PX: f64 = 48.0;

/// マウスから出たビュー操作。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
    /// 絵を画面上で動かす量 (物理px)。正の x で右、正の y で下。
    Pan(Vec2),
    /// ズームの段数と、画面上で固定する点。
    Zoom { steps: i32, focus: Point },
}

/// 中ボタンで掴んでいる状態。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    /// 押したが、位置がまだ分からない。次に届いた位置を起点にする。
    Waiting,
    /// 最後に届いた位置。次の移動との差がパンの量になる。
    Active { last: Point },
}

/// マウスの状態機械。
#[derive(Debug, Clone, Copy, Default)]
pub struct Pointer {
    /// 最後に届いたポインタの画面位置 (物理px)。ズームの固定点に使う。
    cursor: Option<Point>,
    /// 中ボタンのドラッグ。押していなければ None。
    drag: Option<Drag>,
    /// Ctrl + ホイールで溜めた端数 (段数)。1段に満たないぶんを次へ持ち越す。
    zoom_fraction: f64,
}

impl Pointer {
    pub fn new() -> Self {
        Self::default()
    }

    /// ポインタの位置が届いた。中ボタンで掴んでいれば、動いた量を返す。
    pub fn cursor_moved(&mut self, position: PhysicalPosition<f64>) -> Option<Vec2> {
        let at = Point::new(position.x, position.y);
        if !at.x.is_finite() || !at.y.is_finite() {
            return None;
        }
        self.cursor = Some(at);
        match self.drag {
            None => None,
            Some(Drag::Waiting) => {
                self.drag = Some(Drag::Active { last: at });
                None
            }
            Some(Drag::Active { last }) => {
                self.drag = Some(Drag::Active { last: at });
                Some(at - last)
            }
        }
    }

    /// ボタンの押し下げと上げ。中ボタンだけを見る。
    pub fn mouse_button(&mut self, button: MouseButton, state: ElementState) {
        if button != MouseButton::Middle {
            return;
        }
        self.drag = match state {
            ElementState::Pressed => Some(match self.cursor {
                Some(last) => Drag::Active { last },
                None => Drag::Waiting,
            }),
            ElementState::Released => None,
        };
    }

    /// フォーカスを失った。掴んでいたら離す。
    pub fn focus_lost(&mut self) {
        self.drag = None;
    }

    /// ホイールを回した。Ctrl ならズーム、そうでなければパン。
    pub fn wheel(
        &mut self,
        delta: MouseScrollDelta,
        dpi: f64,
        modifiers: ModifiersState,
    ) -> Option<PointerEvent> {
        if !dpi.is_finite() || dpi <= 0.0 {
            return None;
        }
        let (x, y, pixels) = delta_xy(delta)?;
        if modifiers.control_key() {
            return self.zoom(y, pixels, dpi);
        }
        let mut pan = if pixels {
            Vec2::new(x, y)
        } else {
            Vec2::new(x * LINE_PX * dpi, y * LINE_PX * dpi)
        };
        if !pan.x.is_finite() || !pan.y.is_finite() {
            return None;
        }
        // Ctrl を離して回したら、溜めていたズームの端数は捨てる。
        self.zoom_fraction = 0.0;
        if modifiers.shift_key() && pan.x == 0.0 {
            pan = Vec2::new(pan.y, 0.0);
        }
        (pan != Vec2::ZERO).then_some(PointerEvent::Pan(pan))
    }

    /// Ctrl + ホイールのズーム。1段に満たないぶんは端数として溜める。
    fn zoom(&mut self, y: f64, pixels: bool, dpi: f64) -> Option<PointerEvent> {
        // LineDelta の y はそのまま段数。PixelDelta は物理px なので論理px へ戻す。
        let amount = if pixels { y / (LINE_PX * dpi) } else { y };
        if !amount.is_finite() {
            return None;
        }
        // 固定点が決まらないうちは、溜めずに何もしない。
        let focus = self.cursor?;
        // 向きが変わったら、前の向きで溜めた端数は使わない。
        let mut base = self.zoom_fraction;
        if base != 0.0 && amount != 0.0 && base.signum() != amount.signum() {
            base = 0.0;
        }
        let total = base + amount;
        if !total.is_finite() {
            return None;
        }
        let whole = total.trunc();
        self.zoom_fraction = total - whole;
        let steps = whole as i32;
        (steps != 0).then_some(PointerEvent::Zoom { steps, focus })
    }
}

/// ホイールの量を (x, y, 画素か) にほどく。非有限なら捨てる。
fn delta_xy(delta: MouseScrollDelta) -> Option<(f64, f64, bool)> {
    let (x, y, pixels) = match delta {
        MouseScrollDelta::LineDelta(x, y) => (f64::from(x), f64::from(y), false),
        MouseScrollDelta::PixelDelta(p) => (p.x, p.y, true),
    };
    (x.is_finite() && y.is_finite()).then_some((x, y, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(x: f32, y: f32) -> MouseScrollDelta {
        MouseScrollDelta::LineDelta(x, y)
    }

    fn pixels(x: f64, y: f64) -> MouseScrollDelta {
        MouseScrollDelta::PixelDelta(PhysicalPosition::new(x, y))
    }

    fn at(x: f64, y: f64) -> PhysicalPosition<f64> {
        PhysicalPosition::new(x, y)
    }

    #[test]
    fn 行のホイールは論理48pxをdpi倍の物理pxにする() {
        let mut pointer = Pointer::new();
        assert_eq!(
            pointer.wheel(line(0.0, 1.0), 1.0, ModifiersState::empty()),
            Some(PointerEvent::Pan(Vec2::new(0.0, 48.0)))
        );
        assert_eq!(
            pointer.wheel(line(2.0, -1.0), 2.0, ModifiersState::empty()),
            Some(PointerEvent::Pan(Vec2::new(192.0, -96.0)))
        );
    }

    #[test]
    fn 画素のホイールは物理pxのまま() {
        let mut pointer = Pointer::new();
        assert_eq!(
            pointer.wheel(pixels(12.0, -30.0), 2.0, ModifiersState::empty()),
            Some(PointerEvent::Pan(Vec2::new(12.0, -30.0)))
        );
    }

    #[test]
    fn シフトを押していれば縦のホイールを左右のパンにする() {
        let mut pointer = Pointer::new();
        assert_eq!(
            pointer.wheel(line(0.0, 1.0), 1.0, ModifiersState::SHIFT),
            Some(PointerEvent::Pan(Vec2::new(48.0, 0.0)))
        );
        // 環境が先に入れ替えて x に入れていればそのまま。
        assert_eq!(
            pointer.wheel(line(1.0, 0.0), 1.0, ModifiersState::SHIFT),
            Some(PointerEvent::Pan(Vec2::new(48.0, 0.0)))
        );
    }

    #[test]
    fn コントロールを押していればズームになる() {
        let mut pointer = Pointer::new();
        pointer.cursor_moved(at(120.0, 80.0));
        let focus = Point::new(120.0, 80.0);
        assert_eq!(
            pointer.wheel(line(0.0, 1.0), 2.0, ModifiersState::CONTROL),
            Some(PointerEvent::Zoom { steps: 1, focus })
        );
        assert_eq!(
            pointer.wheel(line(0.0, -2.0), 2.0, ModifiersState::CONTROL),
            Some(PointerEvent::Zoom { steps: -2, focus })
        );
        // 画素は 48 論理px で1段。dpi 2 なら 96 物理px。
        assert_eq!(
            pointer.wheel(pixels(0.0, 96.0), 2.0, ModifiersState::CONTROL),
            Some(PointerEvent::Zoom { steps: 1, focus })
        );
    }

    #[test]
    fn ズームの端数は溜めて整数ぶんだけ出す() {
        let mut pointer = Pointer::new();
        pointer.cursor_moved(at(10.0, 20.0));
        let focus = Point::new(10.0, 20.0);
        // 24px は半分の段。まだ出さない。
        assert_eq!(
            pointer.wheel(pixels(0.0, 24.0), 1.0, ModifiersState::CONTROL),
            None
        );
        // もう半分で1段。
        assert_eq!(
            pointer.wheel(pixels(0.0, 24.0), 1.0, ModifiersState::CONTROL),
            Some(PointerEvent::Zoom { steps: 1, focus })
        );
        // 端数は残っていないので、次も半分では出ない。
        assert_eq!(
            pointer.wheel(pixels(0.0, 24.0), 1.0, ModifiersState::CONTROL),
            None
        );
    }

    #[test]
    fn 向きが変わったら溜めた端数を捨てる() {
        let mut pointer = Pointer::new();
        pointer.cursor_moved(at(10.0, 20.0));
        assert_eq!(
            pointer.wheel(line(0.0, 0.6), 1.0, ModifiersState::CONTROL),
            None
        );
        // そのまま足すと -0.6 で 0 段のまま。捨てるので -1.2 で -1 段になる。
        assert_eq!(
            pointer.wheel(line(0.0, -1.2), 1.0, ModifiersState::CONTROL),
            Some(PointerEvent::Zoom {
                steps: -1,
                focus: Point::new(10.0, 20.0)
            })
        );
    }

    #[test]
    fn コントロールを離して回したら端数を捨てる() {
        let mut pointer = Pointer::new();
        pointer.cursor_moved(at(10.0, 20.0));
        assert_eq!(
            pointer.wheel(line(0.0, 0.6), 1.0, ModifiersState::CONTROL),
            None
        );
        assert_eq!(
            pointer.wheel(line(0.0, 1.0), 1.0, ModifiersState::empty()),
            Some(PointerEvent::Pan(Vec2::new(0.0, 48.0)))
        );
        // 前の 0.6 が残っていれば 1.2 で1段になるが、捨てたので0段。
        assert_eq!(
            pointer.wheel(line(0.0, 0.6), 1.0, ModifiersState::CONTROL),
            None
        );
    }

    #[test]
    fn 位置が届いていなければコントロールのホイールは何もしない() {
        let mut pointer = Pointer::new();
        assert_eq!(
            pointer.wheel(line(0.0, 1.0), 1.0, ModifiersState::CONTROL),
            None
        );
        // 溜めていないので、位置が届いたあと1段ぶんで出る。
        pointer.cursor_moved(at(5.0, 6.0));
        assert_eq!(
            pointer.wheel(line(0.0, 1.0), 1.0, ModifiersState::CONTROL),
            Some(PointerEvent::Zoom {
                steps: 1,
                focus: Point::new(5.0, 6.0)
            })
        );
    }

    #[test]
    fn 中ボタンで掴んで動かした量だけパンする() {
        let mut pointer = Pointer::new();
        assert_eq!(pointer.cursor_moved(at(10.0, 10.0)), None);
        pointer.mouse_button(MouseButton::Middle, ElementState::Pressed);
        assert_eq!(
            pointer.cursor_moved(at(30.0, 20.0)),
            Some(Vec2::new(20.0, 10.0))
        );
        assert_eq!(
            pointer.cursor_moved(at(25.0, 25.0)),
            Some(Vec2::new(-5.0, 5.0))
        );
        pointer.mouse_button(MouseButton::Middle, ElementState::Released);
        assert_eq!(pointer.cursor_moved(at(100.0, 100.0)), None);
        // 中ボタン以外では掴まない。
        pointer.mouse_button(MouseButton::Left, ElementState::Pressed);
        assert_eq!(pointer.cursor_moved(at(120.0, 100.0)), None);
    }

    #[test]
    fn 押したときの位置が分からなければ次の位置から始める() {
        let mut pointer = Pointer::new();
        pointer.mouse_button(MouseButton::Middle, ElementState::Pressed);
        // 最初の位置は起点にするだけで、動いた量にはしない。
        assert_eq!(pointer.cursor_moved(at(10.0, 10.0)), None);
        assert_eq!(
            pointer.cursor_moved(at(16.0, 12.0)),
            Some(Vec2::new(6.0, 2.0))
        );
    }

    #[test]
    fn フォーカスを失ったら掴むのをやめる() {
        let mut pointer = Pointer::new();
        pointer.cursor_moved(at(10.0, 10.0));
        pointer.mouse_button(MouseButton::Middle, ElementState::Pressed);
        assert_eq!(
            pointer.cursor_moved(at(20.0, 10.0)),
            Some(Vec2::new(10.0, 0.0))
        );
        pointer.focus_lost();
        assert_eq!(pointer.cursor_moved(at(40.0, 10.0)), None);
    }

    #[test]
    fn 有限でない値は捨てる() {
        let mut pointer = Pointer::new();
        assert_eq!(pointer.cursor_moved(at(f64::NAN, 0.0)), None);
        assert_eq!(pointer.cursor_moved(at(f64::INFINITY, 0.0)), None);
        // 位置は覚えていないので、ズームは何もしない。
        assert_eq!(
            pointer.wheel(line(0.0, 1.0), 1.0, ModifiersState::CONTROL),
            None
        );
        assert_eq!(
            pointer.wheel(line(f32::NAN, 1.0), 1.0, ModifiersState::empty()),
            None
        );
        assert_eq!(
            pointer.wheel(pixels(0.0, f64::NAN), 1.0, ModifiersState::empty()),
            None
        );
        pointer.cursor_moved(at(10.0, 10.0));
        assert_eq!(
            pointer.wheel(line(0.0, 1.0), f64::NAN, ModifiersState::CONTROL),
            None
        );
    }
}
