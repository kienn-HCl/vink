//! `~` — カーソル直下の区間の直線と曲線を切り替える (§4.1、M14)。
//!
//! 直線は前後の頂点から曲がり方を決めて3次の曲線にし、曲線は端点を結ぶ直線にする
//! (制御点は捨てる。戻すなら `u`)。大文字と小文字を入れ替える vim の `~` からの類推。

use super::*;
use kurbo::{Line, ParamCurve, ParamCurveNearest, PathEl, PathSeg};

/// パスの中の区間1つ。`element` はその区間を表す要素の位置。閉じる線 (`ClosePath` が
/// 引く、終点から始点への直線) なら `ClosePath` の位置。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Segment {
    element: usize,
    from: Point,
    seg: PathSeg,
}

/// 区間を要素の並びの順に拾う。始点に戻っている閉じる線 (長さ 0) は数えない。
fn segments(elements: &[PathEl]) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut current = Point::ZERO;
    let mut start = Point::ZERO;
    for (element, el) in elements.iter().enumerate() {
        let seg = match *el {
            PathEl::MoveTo(p) => {
                current = p;
                start = p;
                continue;
            }
            PathEl::LineTo(p) => PathSeg::Line(Line::new(current, p)),
            PathEl::QuadTo(c, p) => PathSeg::Quad(kurbo::QuadBez::new(current, c, p)),
            PathEl::CurveTo(c1, c2, p) => PathSeg::Cubic(kurbo::CubicBez::new(current, c1, c2, p)),
            PathEl::ClosePath => {
                if current == start {
                    continue;
                }
                PathSeg::Line(Line::new(current, start))
            }
        };
        segments.push(Segment {
            element,
            from: current,
            seg,
        });
        current = seg.end();
    }
    segments
}

/// 区間の始点での向きを決める。前の区間が曲線ならその向きを引き継ぎ (継ぎ目をなめらかに)、
/// 直線なら前の頂点から Catmull-Rom で決める。前が無ければ `None`。
fn tangent_in(previous: Option<&Segment>, from: Point, to: Point) -> Option<Vec2> {
    let previous = previous?;
    let length = (to - from).hypot() / 3.0;
    match previous.seg {
        PathSeg::Cubic(cubic) if cubic.p2 != from => {
            Some((from - cubic.p2) / (from - cubic.p2).hypot() * length)
        }
        PathSeg::Quad(quad) if quad.p1 != from => {
            Some((from - quad.p1) / (from - quad.p1).hypot() * length)
        }
        _ => Some((to - previous.from) / 6.0),
    }
}

/// 区間の終点での向き。後ろの区間について [`tangent_in`] と同じ。
fn tangent_out(next: Option<&Segment>, from: Point, to: Point) -> Option<Vec2> {
    let next = next?;
    let length = (to - from).hypot() / 3.0;
    match next.seg {
        PathSeg::Cubic(cubic) if cubic.p1 != to => {
            Some((cubic.p1 - to) / (cubic.p1 - to).hypot() * length)
        }
        PathSeg::Quad(quad) if quad.p1 != to => {
            Some((quad.p1 - to) / (quad.p1 - to).hypot() * length)
        }
        _ => Some((next.seg.end() - from) / 6.0),
    }
}

/// 直線 `from → to` を曲げた制御点。前後の区間から向きを決め、それでも曲がらなければ
/// (前後が無いか、一直線に並んでいれば) 進む向きの左へ決まった量だけ膨らませる。
fn bend(
    previous: Option<&Segment>,
    next: Option<&Segment>,
    from: Point,
    to: Point,
) -> (Point, Point) {
    let along = to - from;
    let c1 = from + tangent_in(previous, from, to).unwrap_or(along / 3.0);
    let c2 = to - tangent_out(next, from, to).unwrap_or(along / 3.0);
    let length = along.hypot();
    let off = |p: Point| along.cross(p - from).abs();
    if off(c1).max(off(c2)) > 1e-6 * length * length {
        return (c1, c2);
    }
    // 弦の長さの 1/3 だけ横へずらす。曲線の膨らみは弦の 1/4 になる。
    // 画面は y が下向きなので、(y, -x) が進む向きの左。
    let side = Vec2::new(along.y, -along.x) / 3.0;
    (from + along / 3.0 + side, from + along * (2.0 / 3.0) + side)
}

impl Editor {
    /// `~` — カーソル直下のパスの、カーソルにいちばん近い区間の直線と曲線を切り替える。
    pub(super) fn toggle_segment(&mut self) -> RunResult {
        let id = self.resolve(TargetPolicy::UnderCursor)?[0];
        let Some(leaf) = self.document.leaf(id) else {
            return Err("no object under the cursor".into());
        };
        let Shape::Path(path) = &leaf.object.shape else {
            return Err("~ works on a path".into());
        };
        let cursor = leaf.to_local(self.cursor);
        let mut elements = path.elements().to_vec();
        let segments = segments(&elements);
        let Some(index) = segments
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let a = a.seg.nearest(cursor, 1e-6).distance_sq;
                let b = b.seg.nearest(cursor, 1e-6).distance_sq;
                a.total_cmp(&b)
            })
            .map(|(i, _)| i)
        else {
            return Err("~ works on a path".into());
        };
        let segment = segments[index];
        let (from, to) = (segment.from, segment.seg.end());
        // 前後の区間は同じ部分パスの中だけ (閉じたパスなら一周して繋がる)。
        let connected = |other: &Segment, before: bool| {
            if before {
                other.seg.end() == from
            } else {
                other.from == to
            }
        };
        let previous = index
            .checked_sub(1)
            .map(|i| &segments[i])
            .or_else(|| segments.last())
            .filter(|s| s.element != segment.element && connected(s, true));
        let next = segments
            .get(index + 1)
            .or_else(|| segments.first())
            .filter(|s| s.element != segment.element && connected(s, false));
        match (segment.seg, elements[segment.element]) {
            (PathSeg::Line(_), PathEl::ClosePath) => {
                let (c1, c2) = bend(previous, next, from, to);
                elements.insert(segment.element, PathEl::CurveTo(c1, c2, to));
            }
            (PathSeg::Line(_), _) => {
                let (c1, c2) = bend(previous, next, from, to);
                elements[segment.element] = PathEl::CurveTo(c1, c2, to);
            }
            _ => elements[segment.element] = PathEl::LineTo(to),
        }
        let before = leaf.object.clone();
        let mut after = before.clone();
        after.shape = Shape::Path(BezPath::from_vec(elements));
        self.history.push(
            EditCommand::new(CommandKind::Replace {
                before: vec![Node::Object(before)],
                after: vec![Node::Object(after)],
            }),
            &mut self.document,
        );
        DONE
    }
}
