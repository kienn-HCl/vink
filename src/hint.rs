//! ヒントジャンプのラベル生成と状態 (仕様書 §4.1 の `f` / `F`)。
//!
//! `f` はグリッド交点への2段階ジャンプ。まず縦線(列)を選び、次にその列上の交点を選ぶ。
//! 2段階に分けることで、間引きをせずすべての交点へ2文字ラベルで届く。
//! `F` はオブジェクトへの1段階ジャンプ。

use vello::kurbo::Point;

use crate::document::ObjectId;

/// ラベルに使う文字。home row を先に使い切る (§4.1)。
const LABEL_ALPHABET: &[u8] = b"asdfghjklqwertyuiopzxcvbnm";

/// この数までは1文字ラベルで足りる。
const SINGLE_CHAR_LIMIT: usize = LABEL_ALPHABET.len();

/// 候補の数だけラベルを作る。
///
/// 候補が少なければ1文字、多ければ全部2文字にする。長さを混ぜると
/// 「入力途中で確定できるか」が候補によって変わり、曖昧さが生まれるため (§5)。
pub fn labels(count: usize) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    let letter = |i: usize| LABEL_ALPHABET[i] as char;
    if count <= SINGLE_CHAR_LIMIT {
        return (0..count).map(|i| letter(i).to_string()).collect();
    }
    // 2文字。先頭の文字が同じものが並ぶように割り当てると、
    // 画面上で近い候補のラベルも近くなる。
    (0..count)
        .map(|i| {
            let first = i / SINGLE_CHAR_LIMIT;
            let second = i % SINGLE_CHAR_LIMIT;
            format!("{}{}", letter(first), letter(second))
        })
        .collect()
}

/// ラベルを付けた候補ひとつ。
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    pub label: String,
    /// ラベルを描く位置 (キャンバス座標)。
    pub at: Point,
    /// 何段目に描くか。グリッドが細かいとラベルが重なって読めないので、
    /// 隣り合う候補を段違いにずらす (§6)。
    pub tier: usize,
    pub target: HintTarget,
}

/// ヒントが指しているもの。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HintTarget {
    /// `f` の1段階目。この x 座標の列を選ぶ。
    Column { x: f64 },
    /// `f` の2段階目。この交点へ飛ぶ。
    Point(Point),
    /// `F`。このオブジェクトの代表点へ飛ぶ。
    Object(ObjectId),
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
                Some(target) => HintOutcome::Chosen(target),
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
                tier: 0,
                target: HintTarget::Column { x: i as f64 },
            })
            .collect();
        HintState::new(hints)
    }

    #[test]
    fn 一文字ラベルは一打で確定する() {
        let mut hints = state(3);
        assert_eq!(
            hints.feed('s'),
            HintOutcome::Chosen(HintTarget::Column { x: 1.0 })
        );
    }

    #[test]
    fn 二文字ラベルは二打で確定する() {
        let mut hints = state(30);
        assert_eq!(hints.feed('a'), HintOutcome::Pending);
        assert_eq!(
            hints.feed('s'),
            HintOutcome::Chosen(HintTarget::Column { x: 1.0 })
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
