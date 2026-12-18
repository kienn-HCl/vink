//! コマンドラインの入力状態 — 履歴と補完 (仕様書 §4.4)。
//!
//! 入力中の文字列そのものと、履歴を遡っている最中の位置、補完の候補を持つ。
//! 実行そのものは [`crate::editor`] が引き受ける。

use std::path::Path;

/// `:` コマンドの引数の種類。補完が候補を選ぶのに使う (§4.4)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    /// 引数を取らない。
    None,
    /// ファイル名。パスを補う。
    Path,
    /// `:set` の設定名。設定名を補う。
    Setting,
    /// 数値や色。何も補わない。まわりのファイルが並んでも邪魔なだけなので。
    Value,
    /// フォントのファミリー名 (M13)。空白を含む名前があるので、引数の全体を補う。
    Font,
    /// 自由な文字列 (`:text` の本文)。何も補わない。
    Text,
}

/// 補完の材料。`:` コマンドの登録表 (`editor::ex`) から作る。
///
/// 表から作るので、実装していないコマンドが候補に出ることはない。
#[derive(Debug, Clone, Default)]
pub struct Vocabulary {
    /// コマンド名と引数の種類。名前の順に並べる。設定ファイルで足したコマンド (M10) も入る。
    pub commands: Vec<(String, ArgKind)>,
    /// `:set` の候補。真偽の設定は3つの形、値を取る設定は `name=` の形で並べる。
    pub settings: Vec<String>,
    /// フォントのファミリー名 (M13)。`:font` と `:set font=` の候補。同梱と OS のフォント。
    pub fonts: std::sync::Arc<Vec<String>>,
}

/// 補完の候補と、いま何番目を当てているか。
#[derive(Debug, Clone)]
struct Completion {
    /// 補われない部分。候補はこの後ろに繋ぐ。
    prefix: String,
    candidates: Vec<String>,
    /// 何番目を当てているか。`None` は「一覧を出しただけで、まだ挿入していない」。
    at: Option<usize>,
}

/// 履歴を遡っている最中の状態。
#[derive(Debug, Clone)]
struct Browsing {
    /// 遡り始めたときの入力。絞り込みの接頭辞であり、最新側へ戻ったときに復帰する。
    typed: String,
    /// `matches` の何番目にいるか。
    at: usize,
    /// `typed` を接頭辞に持つ履歴の位置を、新しい順に並べたもの。
    matches: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct CommandLine {
    /// 入力中の文字列 (`:` は含まない)。
    text: String,
    /// 実行した行を古い順に。セッション内だけで保持し、ファイルには残さない (§9)。
    history: Vec<String>,
    browsing: Option<Browsing>,
    completion: Option<Completion>,
    /// IME で変換中の文字列 (M13)。まだ入力ではなく、表示するだけ。確定すると [`Self::insert_str`] で入る。
    preedit: String,
}

impl CommandLine {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// 表示する補完候補と、いま当たっている位置 (まだ挿入していなければ `None`)。
    pub fn candidates(&self) -> Option<(&[String], Option<usize>)> {
        let completion = self.completion.as_ref()?;
        Some((completion.candidates.as_slice(), completion.at))
    }

    /// 補完で置き換えない部分。候補の一覧を出す位置を決めるのに使う。
    pub fn completion_prefix(&self) -> &str {
        self.completion.as_ref().map_or("", |c| c.prefix.as_str())
    }

    /// IME で変換中の文字列。無ければ空。
    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    /// 打ち終えたコマンド名。名前のあとに空白を打って引数の位置にいるときだけ返す (M13 の IME)。
    pub fn finished_command_name(&self) -> Option<&str> {
        self.text
            .trim_start()
            .split_once(char::is_whitespace)
            .map(|(name, _)| name)
    }

    /// `:` を押して入力を始める。
    pub fn open(&mut self) {
        self.text.clear();
        self.browsing = None;
        self.completion = None;
        self.preedit.clear();
    }

    /// 文字を打つ。履歴を遡っている最中なら、そこから編集を続ける。
    pub fn push(&mut self, c: char) {
        self.browsing = None;
        self.completion = None;
        self.text.push(c);
    }

    /// まとまった文字列を打つ。IME で確定した文字列がここに来る (M13)。
    pub fn insert_str(&mut self, text: &str) {
        self.browsing = None;
        self.completion = None;
        self.preedit.clear();
        self.text.push_str(text);
    }

    /// IME の変換中の文字列を差し替える (M13)。空なら変換していない。
    pub fn set_preedit(&mut self, text: &str) {
        self.preedit.clear();
        self.preedit.push_str(text);
    }

    /// 1文字消す。空だったら `false` を返す (呼び出し側がモードを抜ける)。
    pub fn backspace(&mut self) -> bool {
        self.browsing = None;
        self.completion = None;
        self.text.pop().is_some()
    }

    /// 実行する行を取り出す。空でなければ履歴へ積む。
    pub fn take(&mut self) -> String {
        self.browsing = None;
        self.completion = None;
        self.preedit.clear();
        let line = std::mem::take(&mut self.text);
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            // 同じ行が連続で並ばないようにする (vim と同じ)。
            if self.history.last().map(String::as_str) != Some(trimmed) {
                self.history.push(trimmed.to_owned());
            }
        }
        line
    }

    /// 入力を捨てる。
    pub fn clear(&mut self) {
        self.text.clear();
        self.browsing = None;
        self.completion = None;
        self.preedit.clear();
    }

    /// 履歴を1つ遡る / 戻る。打ちかけの文字列を接頭辞として絞り込む (§4.4)。
    pub fn browse(&mut self, older: bool) {
        self.completion = None;
        let browsing = self.browsing.get_or_insert_with(|| {
            let typed = self.text.clone();
            let matches = (0..self.history.len())
                .rev()
                .filter(|&i| self.history[i].starts_with(&typed))
                .collect();
            Browsing {
                typed,
                at: usize::MAX,
                matches,
            }
        });
        if browsing.matches.is_empty() {
            return;
        }
        // `usize::MAX` は「まだ履歴に入っていない (打ちかけの行)」を表す。
        browsing.at = match (older, browsing.at) {
            (true, usize::MAX) => 0,
            (true, at) => (at + 1).min(browsing.matches.len() - 1),
            (false, usize::MAX) => return,
            (false, 0) => usize::MAX,
            (false, at) => at - 1,
        };
        self.text = match browsing.at {
            usize::MAX => browsing.typed.clone(),
            at => self.history[browsing.matches[at]].clone(),
        };
    }

    /// 補完する。同じキーを続けて押すと候補を順に送る (§4.4)。
    ///
    /// `list_dir` はディレクトリの中身を返す関数。テストから差し替えられるように
    /// 引数で受ける。
    pub fn complete(
        &mut self,
        forward: bool,
        vocabulary: &Vocabulary,
        list_dir: &dyn Fn(&Path) -> Vec<Entry>,
    ) {
        self.browsing = None;
        if let Some(completion) = self.completion.as_mut() {
            let len = completion.candidates.len();
            let at = match (completion.at, forward) {
                // 一覧を出しただけの状態からは、両端のどちらかへ入る。
                (None, true) => 0,
                (None, false) => len - 1,
                (Some(i), true) => (i + 1) % len,
                (Some(i), false) => (i + len - 1) % len,
            };
            completion.at = Some(at);
            self.text = format!("{}{}", completion.prefix, completion.candidates[at]);
            return;
        }

        // フォント名は空白を含むので、最後の空白で切らず引数の全体を補う。
        let (prefix, candidates) =
            if let Some((prefix, stem)) = font_argument(&self.text, vocabulary) {
                let lower = stem.to_lowercase();
                let candidates = vocabulary
                    .fonts
                    .iter()
                    .filter(|name| name.to_lowercase().starts_with(&lower))
                    .cloned()
                    .collect();
                (prefix.to_owned(), candidates)
            } else {
                let (prefix, stem) = split_for_completion(&self.text);
                let candidates = Self::word_candidates(prefix, stem, vocabulary, list_dir);
                (prefix.to_owned(), candidates)
            };
        if candidates.is_empty() {
            return;
        }
        // 1つしかなければそのまま入れる。複数あるときの1回目は一覧を出すだけにして、
        // 2回目から送る。いきなり第一候補が入ると、望んだものでなかったときに
        // 打ち直しになるため。
        let at = (candidates.len() == 1).then_some(0);
        if let Some(at) = at {
            self.text = format!("{prefix}{}", candidates[at]);
        }
        self.completion = Some(Completion {
            prefix,
            candidates,
            at,
        });
    }

    /// 空白で区切った最後の語の候補。コマンド名か、コマンドの取る引数の種類で決まる。
    fn word_candidates(
        prefix: &str,
        stem: &str,
        vocabulary: &Vocabulary,
        list_dir: &dyn Fn(&Path) -> Vec<Entry>,
    ) -> Vec<String> {
        match command_of(prefix) {
            // 最初の語はコマンド名。
            None => matching(
                vocabulary.commands.iter().map(|(name, _)| name.as_str()),
                stem,
            ),
            // 引数は、そのコマンドが何を取るかで候補を変える。
            Some(name) => match vocabulary.commands.iter().find(|(n, _)| n == name) {
                Some((_, ArgKind::Setting)) => {
                    matching(vocabulary.settings.iter().map(String::as_str), stem)
                }
                Some((_, ArgKind::Path)) => path_candidates(stem, list_dir),
                _ => Vec::new(),
            },
        }
    }
}

/// フォント名を補う場面なら、補わない部分と補う部分 (引数の全体) に分ける (M13)。
///
/// `:font Noto S` と `:set font=Noto S` の2つ。どちらも名前に空白を含みうる。
fn font_argument<'a>(text: &'a str, vocabulary: &Vocabulary) -> Option<(&'a str, &'a str)> {
    let name = text.split_whitespace().next()?;
    let rest = text.strip_prefix(name)?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let start = text.len() - rest.trim_start().len();
    let argument = &text[start..];
    match vocabulary.commands.iter().find(|(n, _)| n == name)?.1 {
        ArgKind::Font => Some(text.split_at(start)),
        ArgKind::Setting => {
            argument.strip_prefix("font=")?;
            Some(text.split_at(start + "font=".len()))
        }
        _ => None,
    }
}

/// 入力を「補わない部分」と「補う部分」に分ける。
///
/// 最初の語はコマンド名なので、空白より前だけなら全体が補う対象。空白があれば
/// 以降が引数で、そこを補う。
fn split_for_completion(text: &str) -> (&str, &str) {
    match text.rfind(char::is_whitespace) {
        Some(i) => text.split_at(i + 1),
        None => ("", text),
    }
}

/// 補わない部分からコマンド名を取り出す。まだコマンド名を打っている途中なら `None`。
fn command_of(prefix: &str) -> Option<&str> {
    let name = prefix.split_whitespace().next()?;
    (!name.is_empty()).then_some(name)
}

fn matching<'a>(names: impl Iterator<Item = &'a str>, stem: &str) -> Vec<String> {
    names
        .filter(|name| name.starts_with(stem))
        .map(str::to_owned)
        .collect()
}

/// ディレクトリの中身1つ。
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

/// ファイルパスの候補。打ちかけのパスを含むディレクトリを見る。
fn path_candidates(stem: &str, list_dir: &dyn Fn(&Path) -> Vec<Entry>) -> Vec<String> {
    let (dir, file) = match stem.rfind('/') {
        Some(i) => (&stem[..=i], &stem[i + 1..]),
        None => ("", stem),
    };
    let base = if dir.is_empty() { "." } else { dir };
    let mut candidates: Vec<String> = list_dir(Path::new(base))
        .into_iter()
        .filter(|entry| entry.name.starts_with(file))
        .map(|entry| {
            // ディレクトリは末尾に `/` を付けて、そのまま掘り進められるようにする。
            let suffix = if entry.is_dir { "/" } else { "" };
            format!("{dir}{}{suffix}", entry.name)
        })
        .collect();
    candidates.sort();
    candidates
}

/// 実際のディレクトリを読む。`complete` の既定の引数。
///
/// ファイルシステムに触るのはここだけ。補完の組み立ては引数で受けた一覧だけを見る。
pub fn read_dir(dir: &Path) -> Vec<Entry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            Some(Entry {
                name: entry.file_name().to_str()?.to_owned(),
                is_dir: entry.file_type().ok()?.is_dir(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::vocabulary;

    fn line_with_history(history: &[&str]) -> CommandLine {
        let mut line = CommandLine::default();
        for entry in history {
            line.open();
            for c in entry.chars() {
                line.push(c);
            }
            line.take();
        }
        line
    }

    fn type_text(line: &mut CommandLine, text: &str) {
        for c in text.chars() {
            line.push(c);
        }
    }

    /// テスト用のディレクトリ。実際のファイルシステムを見に行かない。
    pub(super) fn fake_dir(_: &Path) -> Vec<Entry> {
        ["alpha.svg", "beta.svg", "note.txt"]
            .into_iter()
            .map(|name| Entry {
                name: name.to_owned(),
                is_dir: false,
            })
            .collect()
    }

    #[test]
    fn 実行した行が履歴に積まれる() {
        let line = line_with_history(&["w a.svg", "q"]);
        assert_eq!(line.history, vec!["w a.svg", "q"]);
    }

    #[test]
    fn 空行と連続する同じ行は積まない() {
        let mut line = line_with_history(&["q"]);
        line.open();
        line.take();
        line.open();
        type_text(&mut line, "q");
        line.take();
        assert_eq!(line.history, vec!["q"]);
    }

    #[test]
    fn 履歴を新しい順に遡る() {
        let mut line = line_with_history(&["w a.svg", "q", "set ruler"]);
        line.open();
        line.browse(true);
        assert_eq!(line.text(), "set ruler");
        line.browse(true);
        assert_eq!(line.text(), "q");
        line.browse(true);
        assert_eq!(line.text(), "w a.svg");
        // これ以上は遡らない
        line.browse(true);
        assert_eq!(line.text(), "w a.svg");
    }

    #[test]
    fn 遡ってから戻ると打ちかけの行に返る() {
        let mut line = line_with_history(&["q", "w a.svg"]);
        line.open();
        type_text(&mut line, "se");
        line.browse(true);
        line.browse(false);
        assert_eq!(line.text(), "se", "打ちかけの行へ戻る");
    }

    #[test]
    fn 打ちかけの文字列で絞り込む() {
        let mut line = line_with_history(&["w a.svg", "q", "w b.svg"]);
        line.open();
        type_text(&mut line, "w ");
        line.browse(true);
        assert_eq!(line.text(), "w b.svg");
        line.browse(true);
        assert_eq!(line.text(), "w a.svg", "q は接頭辞が違うので飛ばす");
    }

    #[test]
    fn 一回目のtabは一覧を出すだけ() {
        // いきなり第一候補が入ると、望んだものでなかったときに打ち直しになる。
        let mut line = CommandLine::default();
        line.open();
        type_text(&mut line, "en");
        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "en", "入力はそのまま");
        let (candidates, at) = line.candidates().expect("一覧は出る");
        assert_eq!(candidates, ["enew", "enew!"]);
        assert_eq!(at, None, "まだどれも当たっていない");

        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "enew");
        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "enew!");
        // 一周する
        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "enew");
    }

    #[test]
    fn setの設定名を補完する() {
        let mut line = CommandLine::default();
        line.open();
        type_text(&mut line, "set g");
        line.complete(true, &vocabulary(), &fake_dir);
        let (candidates, _) = line.candidates().expect("一覧が出る");
        assert_eq!(candidates, ["grid", "grid!", "gridwidth="]);
        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "set grid");
    }

    #[test]
    fn 設定名を打っていない状態でも一覧を出す() {
        let mut line = CommandLine::default();
        line.open();
        type_text(&mut line, "set ");
        line.complete(true, &vocabulary(), &fake_dir);
        let (candidates, _) = line.candidates().expect("全部並ぶ");
        assert_eq!(candidates.len(), vocabulary().settings.len());
    }

    #[test]
    fn 逆向きにも送れる() {
        let mut line = CommandLine::default();
        line.open();
        type_text(&mut line, "en");
        line.complete(false, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "en", "1回目は一覧だけ");
        line.complete(false, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "enew!", "後ろから当たる");
    }

    #[test]
    fn 候補が1つなら確定する() {
        let mut line = CommandLine::default();
        line.open();
        type_text(&mut line, "res");
        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "resize", "1つしかなければそのまま入る");
        let (candidates, at) = line.candidates().unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(at, Some(0));
    }

    #[test]
    fn 該当しなければ何もしない() {
        let mut line = CommandLine::default();
        line.open();
        type_text(&mut line, "zzz");
        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "zzz");
    }

    #[test]
    fn 引数の位置ではファイル名を補完する() {
        let mut line = CommandLine::default();
        line.open();
        type_text(&mut line, "w a");
        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "w alpha.svg", "1つしかなければそのまま入る");
    }

    #[test]
    fn 補完候補は複数のとき並べて出す() {
        let mut line = CommandLine::default();
        line.open();
        type_text(&mut line, "e");
        line.complete(true, &vocabulary(), &fake_dir);
        line.complete(true, &vocabulary(), &fake_dir);
        let (candidates, at) = line.candidates().expect("複数あるはず");
        assert!(candidates.contains(&"enew".to_owned()));
        assert_eq!(candidates[at.expect("当たっている")], line.text());
    }

    #[test]
    fn 文字を打つと補完も履歴も打ち切る() {
        let mut line = line_with_history(&["q"]);
        line.open();
        line.browse(true);
        assert_eq!(line.text(), "q");
        line.push('!');
        assert_eq!(line.text(), "q!");
        // 続けて遡ると、いまの入力を接頭辞に取り直す
        line.browse(true);
        assert_eq!(line.text(), "q!", "q! で始まる履歴は無い");
    }

    /// フォント名を並べた語彙。テストでは OS のフォントを読まないので、ここで差し替える。
    fn with_fonts(names: &[&str]) -> Vocabulary {
        let mut vocabulary = vocabulary();
        vocabulary.fonts = std::sync::Arc::new(names.iter().map(|n| (*n).to_owned()).collect());
        vocabulary
    }

    #[test]
    fn フォント名は空白をまたいで補う() {
        let vocabulary = with_fonts(&["Noto Sans JP", "Noto Serif", "DejaVu Sans"]);
        let mut line = CommandLine::default();
        type_text(&mut line, "font noto s");
        line.complete(true, &vocabulary, &fake_dir);
        assert_eq!(line.text(), "font noto s", "候補が2つなら一覧だけ");
        assert_eq!(line.completion_prefix(), "font ");
        line.complete(true, &vocabulary, &fake_dir);
        assert_eq!(line.text(), "font Noto Sans JP");

        let mut line = CommandLine::default();
        type_text(&mut line, "set font=deja");
        line.complete(true, &vocabulary, &fake_dir);
        assert_eq!(line.text(), "set font=DejaVu Sans");
    }

    #[test]
    fn 確定した文字列は変換中の文字を消して入る() {
        let mut line = CommandLine::default();
        type_text(&mut line, "text ");
        line.set_preedit("にほんご");
        assert_eq!(line.preedit(), "にほんご");
        line.insert_str("日本語");
        assert_eq!(line.text(), "text 日本語");
        assert_eq!(line.preedit(), "");
    }
}

#[cfg(test)]
mod argument_tests {
    use super::tests::*;
    use super::*;
    use crate::editor::vocabulary;

    #[test]
    fn ファイル名を取らないコマンドの引数は補完しない() {
        // `:set gr<Tab>` でまわりのファイルが並んでも邪魔なだけ。
        let mut line = CommandLine::default();
        line.open();
        for c in "set a".chars() {
            line.push(c);
        }
        line.complete(true, &vocabulary(), &fake_dir);
        assert_eq!(line.text(), "set a");
    }

    #[test]
    fn ディレクトリは末尾にスラッシュが付く() {
        let list = |_: &Path| {
            vec![Entry {
                name: "assets".to_owned(),
                is_dir: true,
            }]
        };
        let mut line = CommandLine::default();
        line.open();
        for c in "e ".chars() {
            line.push(c);
        }
        line.complete(true, &vocabulary(), &list);
        assert_eq!(line.text(), "e assets/", "1つしかなければそのまま入る");
    }
}
