//! コマンドライン (§4.4): 入力、履歴、補完、`:set` の表示の設定。

use super::*;

#[test]
fn setで相対目盛りを切り替える() {
    let mut editor = Editor::default();
    assert!(!editor.relative_ruler, "既定では出さない");

    feed(&mut editor, ":set ruler<CR>");
    assert!(editor.relative_ruler);
    feed(&mut editor, ":set noruler<CR>");
    assert!(!editor.relative_ruler);
}

#[test]
fn 知らない設定はエラーになる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":set nosuch<CR>");
    assert!(has_error(&editor));
}

#[test]
fn setでグリッド幅を変えられる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":set gridwidth=16<CR>");
    assert_eq!(editor.grid, 16.0);
    feed(&mut editor, "l");
    assert_eq!(editor.cursor().x % 16.0, 0.0);

    feed(&mut editor, ":set gridwidth=0<CR>");
    assert!(has_error(&editor));
    assert_eq!(editor.grid, 16.0, "不正な値では変えない");
}

#[test]
fn resizeでキャンバスを変えundoで戻せる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":resize 400x300<CR>");
    assert_eq!(editor.document.canvas, Size::new(400.0, 300.0));
    feed(&mut editor, "u");
    assert_eq!(editor.document.canvas, DEFAULT_CANVAS);
}

#[test]
fn コロンでコマンドラインに入り文字が溜まる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":w foo.svg");
    assert_eq!(editor.mode(), Mode::Command);
    assert_eq!(editor.command_line(), "w foo.svg");
}

#[test]
fn escでコマンドラインを破棄する() {
    let mut editor = Editor::default();
    feed(&mut editor, ":w foo<Esc>");
    assert_eq!(editor.mode(), Mode::Normal);
    assert_eq!(editor.command_line(), "");
}

#[test]
fn 空でbackspaceを押すとコマンドラインを抜ける() {
    let mut editor = Editor::default();
    feed(&mut editor, ":w<BS><BS>");
    assert_eq!(editor.mode(), Mode::Normal);
}

#[test]
fn 未知のコマンドはエラーを出す() {
    let mut editor = Editor::default();
    feed(&mut editor, ":nosuch<CR>");
    assert_eq!(editor.mode(), Mode::Normal);
    assert!(has_error(&editor));
}

#[test]
fn gridwidthは幅だけを変え表示は変えない() {
    let mut editor = Editor::default();
    feed(&mut editor, ":set gridwidth=16<CR>");
    assert_eq!(editor.grid, 16.0);
    assert!(editor.show_grid, "幅を変えても線は出たまま");
}

#[test]
fn 真偽の設定は3つの形を受ける() {
    // `opt` / `noopt` / `opt!` は vim と同じ形。
    for (option, read) in [
        ("grid", (|e: &Editor| e.show_grid) as fn(&Editor) -> bool),
        ("ruler", |e: &Editor| e.relative_ruler),
    ] {
        let mut editor = Editor::default();
        feed(&mut editor, &format!(":set {option}<CR>"));
        assert!(read(&editor), "{option} を on にできない");
        feed(&mut editor, &format!(":set no{option}<CR>"));
        assert!(!read(&editor), "no{option} で off にできない");
        feed(&mut editor, &format!(":set {option}!<CR>"));
        assert!(read(&editor), "{option}! で戻せない");
        feed(&mut editor, &format!(":set {option}!<CR>"));
        assert!(!read(&editor), "{option}! でもう一度切り替わらない");
    }
}

#[test]
fn zrとzgで表示を切り替える() {
    let mut editor = Editor::default();
    assert!(editor.show_grid && !editor.relative_ruler, "既定の状態");

    feed(&mut editor, "zr");
    assert!(editor.relative_ruler, "zr で相対目盛りが出る");
    feed(&mut editor, "zr");
    assert!(!editor.relative_ruler, "zr でもう一度消える");

    feed(&mut editor, "zg");
    assert!(!editor.show_grid, "zg でグリッド線が消える");
    feed(&mut editor, "zg");
    assert!(editor.show_grid, "zg でもう一度出る");
}

#[test]
fn 知らない設定はエラーにする() {
    for line in [":set nosuch<CR>", ":set nosuch!<CR>", ":set nosuch=1<CR>"] {
        let mut editor = Editor::default();
        feed(&mut editor, line);
        assert!(has_error(&editor), "{line} がエラーにならない");
    }
}

#[test]
fn 実行した行を遡れる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":set ruler<CR>");
    feed(&mut editor, ":set noruler<CR>");
    feed(&mut editor, ":<Up>");
    assert_eq!(editor.command_line(), "set noruler");
    feed(&mut editor, "<Up>");
    assert_eq!(editor.command_line(), "set ruler");
    feed(&mut editor, "<Down>");
    assert_eq!(editor.command_line(), "set noruler");
}

#[test]
fn ctrlpとctrlnでも遡れる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":set ruler<CR>");
    feed(&mut editor, ":<C-p>");
    assert_eq!(editor.command_line(), "set ruler");
    feed(&mut editor, "<C-n>");
    assert_eq!(editor.command_line(), "", "打ちかけの行へ戻る");
}

#[test]
fn 遡った行をそのまま実行できる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":set ruler<CR>");
    assert!(editor.relative_ruler);
    feed(&mut editor, ":set noruler<CR>");
    assert!(!editor.relative_ruler);
    feed(&mut editor, ":<Up><Up><CR>");
    assert!(editor.relative_ruler, "遡った `:set ruler` が効く");
}

#[test]
fn tabでコマンド名を補完する() {
    let mut editor = Editor::default();
    feed(&mut editor, ":res<Tab>");
    assert_eq!(
        editor.command_line(),
        "resize",
        "1つしかなければそのまま入る"
    );
}

#[test]
fn setの設定名も補完する() {
    let mut editor = Editor::default();
    feed(&mut editor, ":set gridw<Tab>");
    assert_eq!(editor.command_line(), "set gridwidth=");
}

#[test]
fn ペンの設定名も補完する() {
    let mut editor = Editor::default();
    feed(&mut editor, ":set strokew<Tab>");
    assert_eq!(editor.command_line(), "set strokewidth=");
}

#[test]
fn 補完候補が複数なら並べて出す() {
    let mut editor = Editor::default();
    feed(&mut editor, ":e<Tab>");
    let (candidates, at) = editor.command_candidates().expect("複数あるはず");
    assert!(candidates.len() > 1);
    assert_eq!(at, None, "1回目は一覧だけ");
    let len = candidates.len();

    feed(&mut editor, "<Tab>");
    let (candidates, at) = editor.command_candidates().unwrap();
    assert_eq!(candidates[at.expect("当たっている")], editor.command_line());
    // 逆送りもできる。先頭から戻ると末尾へ回る
    feed(&mut editor, "<S-Tab>");
    let (_, back) = editor.command_candidates().unwrap();
    assert_eq!(back, Some(len - 1));
}

#[test]
fn 補完してから実行できる() {
    let mut editor = Editor::default();
    feed(&mut editor, ":res<Tab> 400x300<CR>");
    assert_eq!(editor.document.canvas, Size::new(400.0, 300.0));
}

#[test]
fn 登録したコマンドはどれも未知のコマンドにならない() {
    for command in ex::EX_COMMANDS {
        let mut editor = Editor::default();
        let result = editor.run(Action::Ex(command.name.to_owned()));
        if let Err(error) = result {
            assert!(
                !error.to_string().starts_with("unknown command"),
                ":{} が登録表にあるのに実行できない",
                command.name
            );
        }
    }
}

#[test]
fn 補完に出るのは登録表のコマンドだけ() {
    // 以前は補完の表と実行の match が別にあり、source や background が
    // 補完で出てくるのに実行すると unknown command になった。今はどちらも登録表を引く
    // (source は M10、background は M12 で実装した)。
    for (stem, name) in [("back", "background"), ("noback", "nobackground")] {
        let mut editor = Editor::default();
        feed(&mut editor, &format!(":{stem}<Tab>"));
        assert!(
            editor.command_line().starts_with(name),
            "{stem} → {}",
            editor.command_line()
        );
    }
    let vocabulary = vocabulary();
    let names: Vec<&str> = vocabulary
        .commands
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    let registered: Vec<&str> = ex::EX_COMMANDS.iter().map(|c| c.name).collect();
    for name in &names {
        assert!(registered.contains(name), "{name}");
    }
    assert_eq!(names.len(), registered.len());
}

#[test]
fn zrとsetは同じ設定を切り替える() {
    let mut editor = Editor::default();
    feed(&mut editor, "zr");
    assert!(editor.relative_ruler);
    feed(&mut editor, ":set ruler!<CR>");
    assert!(!editor.relative_ruler);
    feed(&mut editor, ":set grid!<CR>");
    assert!(!editor.show_grid);
    feed(&mut editor, "zg");
    assert!(editor.show_grid);
}
