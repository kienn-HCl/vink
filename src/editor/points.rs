//! パスの頂点と制御点の編集 (§4.7、M14)。
//!
//! ノーマルの `B` でカーソル直下のパスに入り、頂点と制御点にラベルを振る。ラベルで掴んだ点は
//! カーソルに付いて動く。編集中はドキュメントを変えず、`ESC` で形だけを `Replace` で差し替える。

use super::*;
use kurbo::PathEl;

/// 編集中の状態。
#[derive(Debug, Clone)]
pub(super) struct PointEditState {
    /// 編集しているパス。
    id: ObjectId,
    /// 編集中の形 (キャンバス座標)。
    elements: Vec<PathEl>,
    /// パスの座標系からキャンバス座標への変換。確定のときに戻す。
    world: Affine,
    /// 頂点ごとの、その位置を持つ要素と両側の制御点。
    vertices: Vec<Vertex>,
    /// 掴んでいる点。
    grabbed: Option<Grip>,
    /// 制御点を動かすとき、同じ頂点の反対側の制御点を揃えないか (`c` で切り替える)。
    corner: bool,
}

/// パスの要素の中の1点。`slot` は 0 と 1 が制御点 (2次の曲線は 0 だけ)、2 が要素の終点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    element: usize,
    slot: u8,
}

const END: u8 = 2;

/// 頂点。閉じたパスで終点が始点に戻っているときは、始点と最後の要素の終点が同じ頂点になる。
#[derive(Debug, Clone)]
struct Vertex {
    /// この頂点の位置を持つ要素 (の終点)。
    ends: Vec<usize>,
    /// 頂点へ入ってくる区間の第2制御点。
    incoming: Option<Slot>,
    /// 頂点から出ていく区間の第1制御点。
    outgoing: Option<Slot>,
}

/// 掴めるもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grip {
    Vertex(usize),
    Handle(Slot),
}

/// 編集の見た目 (描画用)。キャンバス座標。
#[derive(Debug, Clone, PartialEq)]
pub struct PointEditView {
    /// 編集中の形。
    pub path: BezPath,
    /// 編集しているパスのスタイル。
    pub style: Style,
    /// 頂点。
    pub vertices: Vec<Point>,
    /// 制御点と、それが付く頂点。
    pub handles: Vec<(Point, Point)>,
    /// 掴んでいる点。
    pub grabbed: Option<Point>,
}

fn point_at(elements: &[PathEl], slot: Slot) -> Option<Point> {
    match (elements.get(slot.element)?, slot.slot) {
        (PathEl::MoveTo(p) | PathEl::LineTo(p), END) => Some(*p),
        (PathEl::QuadTo(c, _), 0) => Some(*c),
        (PathEl::QuadTo(_, p), END) => Some(*p),
        (PathEl::CurveTo(c1, _, _), 0) => Some(*c1),
        (PathEl::CurveTo(_, c2, _), 1) => Some(*c2),
        (PathEl::CurveTo(_, _, p), END) => Some(*p),
        _ => None,
    }
}

fn set_point(elements: &mut [PathEl], slot: Slot, to: Point) {
    let Some(element) = elements.get_mut(slot.element) else {
        return;
    };
    match (element, slot.slot) {
        (PathEl::MoveTo(p) | PathEl::LineTo(p), END) => *p = to,
        (PathEl::QuadTo(c, _), 0) => *c = to,
        (PathEl::QuadTo(_, p), END) => *p = to,
        (PathEl::CurveTo(c1, _, _), 0) => *c1 = to,
        (PathEl::CurveTo(_, c2, _), 1) => *c2 = to,
        (PathEl::CurveTo(_, _, p), END) => *p = to,
        _ => {}
    }
}

/// 要素の並びから頂点を拾う。
fn vertices_of(elements: &[PathEl]) -> Vec<Vertex> {
    let mut vertices: Vec<Vertex> = Vec::new();
    // いまの部分パスの始点 (頂点の番号)。
    let mut start: Option<usize> = None;
    for (i, element) in elements.iter().enumerate() {
        match element {
            PathEl::MoveTo(_) => {
                start = Some(vertices.len());
                vertices.push(Vertex {
                    ends: vec![i],
                    incoming: None,
                    outgoing: None,
                });
            }
            PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) => {
                if let PathEl::CurveTo(..) = element
                    && let Some(previous) = vertices.last_mut()
                {
                    previous.outgoing = Some(Slot {
                        element: i,
                        slot: 0,
                    });
                }
                let incoming = matches!(element, PathEl::CurveTo(..)).then_some(Slot {
                    element: i,
                    slot: 1,
                });
                vertices.push(Vertex {
                    ends: vec![i],
                    incoming,
                    outgoing: None,
                });
            }
            PathEl::ClosePath => {
                // 最後の頂点が始点に戻っていれば、始点と同じ頂点にまとめる。
                if let Some(first) = start.take()
                    && vertices.len() > first + 1
                {
                    let last = vertices.len() - 1;
                    let at = |v: &Vertex| {
                        point_at(
                            elements,
                            Slot {
                                element: v.ends[0],
                                slot: END,
                            },
                        )
                    };
                    if at(&vertices[last]) == at(&vertices[first]) {
                        let merged = vertices.pop().expect("頂点がある");
                        vertices[first].ends.extend(merged.ends);
                        vertices[first].incoming = merged.incoming;
                    }
                }
            }
        }
    }
    vertices
}

impl PointEditState {
    fn vertex_point(&self, vertex: usize) -> Option<Point> {
        let element = *self.vertices.get(vertex)?.ends.first()?;
        point_at(&self.elements, Slot { element, slot: END })
    }

    fn grip_point(&self, grip: Grip) -> Option<Point> {
        match grip {
            Grip::Vertex(vertex) => self.vertex_point(vertex),
            Grip::Handle(slot) => point_at(&self.elements, slot),
        }
    }

    /// ラベルを振る候補。頂点が先、制御点が後。
    fn grips(&self) -> Vec<Grip> {
        let mut grips: Vec<Grip> = (0..self.vertices.len()).map(Grip::Vertex).collect();
        for (element, el) in self.elements.iter().enumerate() {
            let slots: &[u8] = match el {
                PathEl::QuadTo(..) => &[0],
                PathEl::CurveTo(..) => &[0, 1],
                _ => &[],
            };
            grips.extend(
                slots
                    .iter()
                    .map(|&slot| Grip::Handle(Slot { element, slot })),
            );
        }
        grips
    }

    /// 制御点が付く頂点と、その反対側の制御点。
    fn owner(&self, handle: Slot) -> Option<(usize, Option<Slot>)> {
        self.vertices.iter().enumerate().find_map(|(i, vertex)| {
            if vertex.incoming == Some(handle) {
                Some((i, vertex.outgoing))
            } else if vertex.outgoing == Some(handle) {
                Some((i, vertex.incoming))
            } else {
                None
            }
        })
    }

    /// 掴んだ制御点の頂点で、両側の制御点が一直線に並んでいるか (なめらかか)。
    fn is_smooth(&self, handle: Slot) -> bool {
        let Some((vertex, Some(opposite))) = self.owner(handle) else {
            return true;
        };
        let (Some(at), Some(a), Some(b)) = (
            self.vertex_point(vertex),
            point_at(&self.elements, handle),
            point_at(&self.elements, opposite),
        ) else {
            return true;
        };
        let (u, v) = (a - at, b - at);
        if u.hypot() < 1e-9 || v.hypot() < 1e-9 {
            return true;
        }
        u.cross(v).abs() <= 1e-6 * u.hypot() * v.hypot() && u.dot(v) < 0.0
    }

    /// 掴んでいる点を `to` へ動かす。
    fn move_grabbed(&mut self, to: Point) {
        let Some(grip) = self.grabbed else {
            return;
        };
        let Some(from) = self.grip_point(grip) else {
            return;
        };
        if from == to {
            return;
        }
        match grip {
            // 頂点を動かすと、両側の制御点も一緒に動く。
            Grip::Vertex(index) => {
                let delta = to - from;
                let vertex = self.vertices[index].clone();
                for element in vertex.ends {
                    set_point(&mut self.elements, Slot { element, slot: END }, to);
                }
                for handle in [vertex.incoming, vertex.outgoing].into_iter().flatten() {
                    if let Some(point) = point_at(&self.elements, handle) {
                        set_point(&mut self.elements, handle, point + delta);
                    }
                }
            }
            Grip::Handle(handle) => {
                set_point(&mut self.elements, handle, to);
                if self.corner {
                    return;
                }
                // 反対側の制御点を向きだけ揃えて回す。長さは保つ。
                let Some((vertex, Some(opposite))) = self.owner(handle) else {
                    return;
                };
                let (Some(at), Some(other)) = (
                    self.vertex_point(vertex),
                    point_at(&self.elements, opposite),
                ) else {
                    return;
                };
                let direction = to - at;
                let length = (other - at).hypot();
                if direction.hypot() < 1e-9 || length < 1e-9 {
                    return;
                }
                set_point(
                    &mut self.elements,
                    opposite,
                    at - direction / direction.hypot() * length,
                );
            }
        }
    }

    fn path(&self) -> BezPath {
        BezPath::from_vec(self.elements.clone())
    }
}

impl Editor {
    fn point_edit(&self) -> Option<&PointEditState> {
        match &self.state {
            ModeState::Points(state) => Some(state),
            _ => None,
        }
    }

    fn point_edit_mut(&mut self) -> Option<&mut PointEditState> {
        match &mut self.state {
            ModeState::Points(state) => Some(state),
            _ => None,
        }
    }

    /// `B` — カーソル直下のパスの頂点と制御点の編集に入る (§4.7)。入るとすぐラベルを出す。
    pub(super) fn start_point_edit(&mut self) -> RunResult {
        let id = self.resolve(TargetPolicy::UnderCursor)?[0];
        let Some(leaf) = self.document.leaf(id) else {
            return Err("no object under the cursor".into());
        };
        let Shape::Path(path) = &leaf.object.shape else {
            return Err("B works on a path".into());
        };
        let world = leaf.world();
        let mut path = path.clone();
        path.apply_affine(world);
        let elements = path.elements().to_vec();
        let vertices = vertices_of(&elements);
        self.state = ModeState::Points(PointEditState {
            id,
            elements,
            world,
            vertices,
            grabbed: None,
            corner: false,
        });
        self.label_points()
    }

    /// 編集中の頂点と制御点にラベルを振る (`B` で入ったときと、編集中の `f`)。
    pub(super) fn label_points(&mut self) -> RunResult {
        let Some(state) = self.point_edit() else {
            return DONE;
        };
        let candidates: Vec<(Point, HintTarget)> = state
            .grips()
            .into_iter()
            .enumerate()
            .filter_map(|(i, grip)| Some((state.grip_point(grip)?, HintTarget::PathPoint(i))))
            .collect();
        if candidates.is_empty() {
            return Err("no points to edit".into());
        }
        // ラベルはカーソルの所の図形に付く。画面が離れていたら、出す前に戻す (§6)。
        self.follow_cursor();
        self.pending = Some(PendingInput::Hint {
            state: HintState::labeled(candidates),
            operator: None,
        });
        DONE
    }

    /// ラベルで選んだ点を掴み、カーソルをその点へ移す。
    pub(super) fn grab_point(&mut self, index: usize) {
        let Some(state) = self.point_edit_mut() else {
            return;
        };
        let Some(grip) = state.grips().get(index).copied() else {
            return;
        };
        let Some(at) = state.grip_point(grip) else {
            return;
        };
        state.grabbed = Some(grip);
        // 掴み直すたびに、その頂点が今なめらかかどうかから始める。角になっている頂点の制御点を
        // 掴んで動かしても、反対側を勝手に揃えない。
        state.corner = match grip {
            Grip::Handle(handle) => !state.is_smooth(handle),
            Grip::Vertex(_) => false,
        };
        // 掴んだ点はカーソルに付いて動くので、カーソルを点そのものに合わせる (丸めない)。
        self.cursor = at;
    }

    /// 掴んでいる点をカーソルへ合わせる。打鍵のたびに呼ぶ。
    pub(super) fn follow_grabbed_point(&mut self) {
        let cursor = self.cursor;
        if let Some(state) = self.point_edit_mut() {
            state.move_grabbed(cursor);
        }
    }

    /// `c` — 掴んでいる制御点だけを動かすか、反対側も揃えるかを切り替える。
    pub(super) fn toggle_corner(&mut self) -> RunResult {
        let Some(state) = self.point_edit_mut() else {
            return DONE;
        };
        if !matches!(state.grabbed, Some(Grip::Handle(_))) {
            return Err("grab a control point first".into());
        }
        state.corner = !state.corner;
        DONE
    }

    /// `ESC` — 形を確定してノーマルへ戻る。変わっていなければ履歴に積まない。
    pub(super) fn finish_point_edit(&mut self) {
        let ModeState::Points(state) = std::mem::replace(&mut self.state, ModeState::Normal) else {
            return;
        };
        let Some(leaf) = self.document.leaf(state.id) else {
            return;
        };
        let mut path = state.path();
        path.apply_affine(state.world.inverse());
        let before = leaf.object.clone();
        let mut after = before.clone();
        let Shape::Path(original) = &before.shape else {
            return;
        };
        // 行き来の誤差で変わったことにならないよう、キャンバス座標で比べる。
        let mut unchanged = original.clone();
        unchanged.apply_affine(state.world);
        if unchanged.elements() == state.elements.as_slice() {
            return;
        }
        after.shape = Shape::Path(path);
        self.history.push(
            EditCommand::new(CommandKind::Replace {
                before: vec![Node::Object(before)],
                after: vec![Node::Object(after)],
            }),
            &mut self.document,
        );
    }

    /// 編集しているあいだ、描かずにおくパス (編集中の形を [`Editor::point_edit_view`] で描く)。
    pub fn point_edit_target(&self) -> Option<ObjectId> {
        self.point_edit().map(|state| state.id)
    }

    /// 編集の見た目。
    pub fn point_edit_view(&self) -> Option<PointEditView> {
        let state = self.point_edit()?;
        let vertices = (0..state.vertices.len())
            .filter_map(|i| state.vertex_point(i))
            .collect();
        let mut handles = Vec::new();
        for (i, vertex) in state.vertices.iter().enumerate() {
            let Some(at) = state.vertex_point(i) else {
                continue;
            };
            for handle in [vertex.incoming, vertex.outgoing].into_iter().flatten() {
                if let Some(point) = point_at(&state.elements, handle) {
                    handles.push((point, at));
                }
            }
        }
        // 2次の曲線の制御点は頂点に付かないので、区間の始点と組にする。
        for (element, el) in state.elements.iter().enumerate() {
            if let PathEl::QuadTo(c, _) = el
                && let Some(from) = element.checked_sub(1).and_then(|prev| {
                    point_at(
                        &state.elements,
                        Slot {
                            element: prev,
                            slot: END,
                        },
                    )
                })
            {
                handles.push((*c, from));
            }
        }
        let style = self.document.leaf(state.id)?.object.style;
        Some(PointEditView {
            path: state.path(),
            style,
            vertices,
            handles,
            grabbed: state.grabbed.and_then(|grip| state.grip_point(grip)),
        })
    }

    /// 編集中にステータスラインへ出すもの。制御点を掴んでいれば、反対側を揃えるかどうか。
    pub fn point_edit_label(&self) -> Option<&'static str> {
        let state = self.point_edit()?;
        match state.grabbed {
            Some(Grip::Handle(_)) if state.corner => Some("CORNER"),
            Some(Grip::Handle(_)) => Some("SMOOTH"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 閉じたパスの始点と終点は1つの頂点になる() {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.curve_to((10.0, -10.0), (30.0, -10.0), (40.0, 0.0));
        path.curve_to((30.0, 10.0), (10.0, 10.0), (0.0, 0.0));
        path.close_path();
        let elements = path.elements().to_vec();
        let vertices = vertices_of(&elements);
        assert_eq!(vertices.len(), 2);
        assert_eq!(vertices[0].ends, vec![0, 2]);
        // 始点の頂点に、最後の区間の第2制御点と最初の区間の第1制御点が付く。
        assert_eq!(
            vertices[0].incoming,
            Some(Slot {
                element: 2,
                slot: 1
            })
        );
        assert_eq!(
            vertices[0].outgoing,
            Some(Slot {
                element: 1,
                slot: 0
            })
        );

        // 始点を動かすと、終点も両側の制御点も一緒に動く。
        let mut state = PointEditState {
            id: ObjectId(0),
            elements,
            world: Affine::IDENTITY,
            vertices,
            grabbed: Some(Grip::Vertex(0)),
            corner: false,
        };
        state.move_grabbed(Point::new(0.0, 8.0));
        assert_eq!(
            state.elements,
            vec![
                PathEl::MoveTo(Point::new(0.0, 8.0)),
                PathEl::CurveTo(
                    Point::new(10.0, -2.0),
                    Point::new(30.0, -10.0),
                    Point::new(40.0, 0.0)
                ),
                PathEl::CurveTo(
                    Point::new(30.0, 10.0),
                    Point::new(10.0, 18.0),
                    Point::new(0.0, 8.0)
                ),
                PathEl::ClosePath,
            ]
        );
    }
}
