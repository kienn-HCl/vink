//! ジャンプリスト (§4.1 の `<C-o>` / `<C-i>`) — 大きく飛んだ位置の履歴。

use super::*;

/// ジャンプリストに残す位置の数 (§4.1)。vim の `'jumplist'` と同じ 100。
pub(super) const JUMP_LIST_LIMIT: usize = 100;

/// 大きく飛んだ位置の履歴 (§4.1 の `<C-o>` / `<C-i>`)。
///
/// vim のジャンプリストと同じ形。`index` は次に `<C-o>` で戻る位置の1つ後ろを指し、
/// `entries.len()` に等しいとき「履歴の末尾にいる」を表す。
#[derive(Debug, Default)]
pub(super) struct JumpList {
    pub(super) entries: Vec<Point>,
    index: usize,
}

impl JumpList {
    /// 飛ぶ直前の位置を積む。以降の「戻る先」は捨てる。
    pub(super) fn record(&mut self, from: Point) {
        self.entries.truncate(self.index);
        // 同じ場所を続けて積んでも `<C-o>` が空振りするだけなので省く。
        if self.entries.last() != Some(&from) {
            self.entries.push(from);
            if self.entries.len() > JUMP_LIST_LIMIT {
                self.entries.remove(0);
            }
        }
        self.index = self.entries.len();
    }

    /// `<C-o>` — 1つ古い位置。`current` は今のカーソル。
    pub(super) fn back(&mut self, current: Point) -> Option<Point> {
        if self.index == 0 {
            return None;
        }
        // 末尾から戻るときは今の位置も積んでおく。これがないと `<C-i>` で帰れない。
        if self.index == self.entries.len() {
            self.entries.push(current);
        }
        self.index -= 1;
        self.entries.get(self.index).copied()
    }

    /// `<C-i>` — 1つ新しい位置。
    pub(super) fn forward(&mut self) -> Option<Point> {
        if self.index + 1 >= self.entries.len() {
            return None;
        }
        self.index += 1;
        self.entries.get(self.index).copied()
    }
}

impl Editor {
    /// `<C-o>` / `<C-i>` — ジャンプリストを辿る (§4.1)。
    pub(super) fn jump_history(&mut self, direction: JumpDirection, count: u32) -> RunResult {
        let mut moved = false;
        for _ in 0..count.max(1) {
            let next = match direction {
                JumpDirection::Back => self.jumps.back(self.cursor),
                JumpDirection::Forward => self.jumps.forward(),
            };
            let Some(to) = next else { break };
            self.cursor = self.clamp_to_canvas(to);
            moved = true;
        }
        if !moved {
            return Err(match direction {
                JumpDirection::Back => "at the oldest jump",
                JumpDirection::Forward => "at the newest jump",
            }
            .into());
        }
        DONE
    }
}
