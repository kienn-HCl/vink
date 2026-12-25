//! 節を消す・束ねる・ほどくときの居場所の計算 (§4.2、§4.4、§9)。
//!
//! どれもドキュメントは変えず、履歴のコマンドを組み立てる材料 ([`Placement`]) を返す。

use std::collections::HashSet;

use kurbo::Affine;

use super::leaf::World;
use super::{Document, Group, Node, ObjectId, Placement, ROOT, Rigid};

impl Group {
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

impl Document {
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
}
