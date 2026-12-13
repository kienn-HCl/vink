// vink の設定ファイルの例 (M10 の素振り: Rhai)。
// 置き場所: Linux は $XDG_CONFIG_HOME/vink/init.rhai (無ければ ~/.config/vink/init.rhai)、
// Windows は %APPDATA%\vink\init.rhai。環境変数 VINK_CONFIG で上書きできる。
// 書き換えたら :source で読み直す。

// 既定値は :set をそのまま呼ぶ。
vink::ex("set gridwidth=16");
vink::ex("set strokewidth=3");

// キー割り当て: モード ("n" "v" "d")、キー列 (vim 記法)、: コマンド1行。
vink::map("n", "ga", ":fill #e76f51");
vink::map(["n", "v"], "<C-g>", ":set grid!");

// ユーザー定義の : コマンド。名前は大文字で始める。args は名前の後ろの文字列。
let accent = "#e76f51";
vink::command("Accent", |args| {
    vink::ex("fill " + accent);
    if args != "" {
        vink::ex("stroke #264653 " + args);
    }
});

// 引数を数として扱う例。返した文字列はステータスラインに出る。
vink::command("Spin", |args| {
    let n = if args == "" { 4 } else { parse_int(args) };
    for i in 0..n {
        vink::ex("rotate " + (360 / n));
    }
    `rotated ${n} times`
});
