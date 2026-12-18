//! ヒントジャンプのラベル生成と状態 (仕様書 §4.1 の `f` と `F`)。
//!
//! `f` はオブジェクトを、`F` はカーソル直下のオブジェクトの注目点を指す。グリッド交点は
//! 対象にしない。規則的に並んでいるので、相対目盛りを見て `15j` のように数えて動けば
//! 足りる (§9)。ヒントは不規則な位置にあるものを直接指すための道具。

use kurbo::Point;

use crate::document::ObjectId;

/// ラベルに使う文字。home row を先に使い切る (§4.1)。
const LABEL_ALPHABET: &[u8] = b"asdfghjklqwertyuiopzxcvbnm";

/// 候補の数だけラベルを作る。
///
/// 長さは全部そろえ、候補が収まるいちばん短い長さにする。26個までは1文字、676 (26²) 個までは
/// 2文字、それを超えたら3文字…。長さを混ぜると「入力途中で確定できるか」が候補によって
/// 変わり、曖昧さが生まれるため (§5)。
pub fn labels(count: usize) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    let base = LABEL_ALPHABET.len();
    let mut len = 1;
    let mut capacity = base;
    while capacity < count {
        len += 1;
        capacity = capacity.saturating_mul(base);
    }
    // 26進数の各桁を文字にする。先頭の桁が同じものが並ぶように割り当てると、
    // 画面上で近い候補のラベルも近くなる。
    (0..count)
        .map(|i| {
            let mut digits = vec![0; len];
            let mut rest = i;
            for digit in digits.iter_mut().rev() {
                *digit = rest % base;
                rest /= base;
            }
            digits
                .into_iter()
                .map(|d| LABEL_ALPHABET[d] as char)
                .collect()
        })
        .collect()
}

/// ラベルが指すもの。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HintTarget {
    /// `f` — オブジェクト。飛ぶ先はその代表点。
    Object(ObjectId),
    /// `F` — 注目点。飛ぶ先はその点そのもの。
    Point(Point),
    /// 制御点の編集 (`B`) で掴む頂点か制御点。編集の状態が持つ候補の番号。
    PathPoint(usize),
}

/// ラベルを付けた候補ひとつ。
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    pub label: String,
    /// ラベルを描く位置 (キャンバス座標)。
    pub at: Point,
    /// このラベルが指すもの。
    pub target: HintTarget,
}

/// ヒント表示中の状態。
#[derive(Debug, Clone)]
pub struct HintState {
    pub hints: Vec<Hint>,
    /// 入力済みのラベル文字。
    pub typed: String,
}

impl HintState {
    pub fn new(hints: Vec<Hint>) -> Self {
        Self {
            hints,
            typed: String::new(),
        }
    }

    /// 候補 (ラベルを描く位置と指すもの) に、並んだ順にラベルを振る。
    /// 先頭ほど打ちやすい文字になる。
    pub fn labeled(candidates: Vec<(Point, HintTarget)>) -> Self {
        let hints = labels(candidates.len())
            .into_iter()
            .zip(candidates)
            .map(|(label, (at, target))| Hint { label, at, target })
            .collect();
        Self::new(hints)
    }

    /// 1文字受け取る。確定したら対象を返す。
    pub fn feed(&mut self, c: char) -> HintOutcome {
        self.typed.push(c);
        // 全ラベルが同じ長さなので、前方一致が1つに絞れた時点で確定する。
        let matches: Vec<&Hint> = self
            .hints
            .iter()
            .filter(|hint| hint.label.starts_with(&self.typed))
            .collect();
        match matches.len() {
            0 => HintOutcome::NoMatch,
            _ => match matches
                .iter()
                .find(|hint| hint.label == self.typed)
                .map(|hint| hint.target)
            {
                Some(id) => HintOutcome::Chosen(id),
                None => HintOutcome::Pending,
            },
        }
    }

    /// いま入力中の文字で絞り込んだ候補。描画に使う。
    pub fn visible(&self) -> impl Iterator<Item = &Hint> {
        self.hints
            .iter()
            .filter(|hint| hint.label.starts_with(&self.typed))
    }
}

/// ラベル1文字を食わせた結果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HintOutcome {
    /// まだ候補が絞りきれていない。
    Pending,
    /// 対象が決まった。
    Chosen(HintTarget),
    /// どのラベルにも一致しない。
    NoMatch,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 候補が少なければ一文字ラベル() {
        let labels = labels(3);
        assert_eq!(labels, vec!["a", "s", "d"]);
    }

    #[test]
    fn 候補が多ければ全部二文字ラベル() {
        let labels = labels(30);
        assert_eq!(labels.len(), 30);
        assert!(labels.iter().all(|l| l.chars().count() == 2));
        assert_eq!(labels[0], "aa");
        assert_eq!(labels[26], "sa", "27個目で先頭文字が繰り上がる");
    }

    #[test]
    fn 二文字で足りなければ全部三文字ラベル() {
        // 26² = 676 を超えると、以前は文字表の外を読んで落ちた。
        let labels = labels(677);
        assert!(labels.iter().all(|l| l.len() == 3));
        assert_eq!(labels[0], "aaa");
        assert_eq!(labels[676], "saa", "677個目で先頭文字が繰り上がる");
        let unique: std::collections::HashSet<_> = labels.iter().collect();
        assert_eq!(unique.len(), 677);
    }

    #[test]
    fn ちょうど676個なら二文字のまま() {
        let labels = labels(676);
        assert!(labels.iter().all(|l| l.len() == 2));
        assert_eq!(labels[675], "mm");
    }

    #[test]
    fn ラベルは重複しない() {
        let labels = labels(200);
        let mut sorted = labels.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), labels.len());
    }

    #[test]
    fn 候補が0なら空() {
        assert!(labels(0).is_empty());
    }

    fn state(count: usize) -> HintState {
        let hints = labels(count)
            .into_iter()
            .enumerate()
            .map(|(i, label)| Hint {
                label,
                at: Point::new(i as f64, 0.0),
                target: HintTarget::Object(ObjectId(i as u64)),
            })
            .collect();
        HintState::new(hints)
    }

    #[test]
    fn 一文字ラベルは一打で確定する() {
        let mut hints = state(3);
        assert_eq!(
            hints.feed('s'),
            HintOutcome::Chosen(HintTarget::Object(ObjectId(1)))
        );
    }

    #[test]
    fn 二文字ラベルは二打で確定する() {
        let mut hints = state(30);
        assert_eq!(hints.feed('a'), HintOutcome::Pending);
        assert_eq!(
            hints.feed('s'),
            HintOutcome::Chosen(HintTarget::Object(ObjectId(1)))
        );
    }

    #[test]
    fn 点を指すラベルも同じ規則で振る() {
        let mut hints = HintState::labeled(vec![
            (
                Point::new(0.0, 0.0),
                HintTarget::Point(Point::new(0.0, 0.0)),
            ),
            (
                Point::new(8.0, 0.0),
                HintTarget::Point(Point::new(8.0, 0.0)),
            ),
        ]);
        assert_eq!(hints.hints[0].label, "a");
        assert_eq!(
            hints.feed('s'),
            HintOutcome::Chosen(HintTarget::Point(Point::new(8.0, 0.0)))
        );
    }

    #[test]
    fn 一致しない打鍵を報告する() {
        let mut hints = state(3);
        assert_eq!(hints.feed('z'), HintOutcome::NoMatch);
    }

    #[test]
    fn 入力に応じて候補が絞られる() {
        let mut hints = state(30);
        assert_eq!(hints.visible().count(), 30);
        hints.feed('a');
        assert_eq!(hints.visible().count(), 26, "先頭が a のものだけ残る");
    }
}
