<p align="center">
  <img src="docs/logo.svg" alt="vink のロゴ。万年筆のペン先を v に見立て、ink と続けたもの" width="360">
</p>

# vink

vim + ink。
vim的なモーダル操作で描く、キーボード主体のベクターお絵かきツール。

描くのにマウスやペンを使わず、vim の「オペレータ + モーション」という文法をそのまま描画に持ち込むことを狙っている。
文法に一貫性を持たせることで、ドットリピート、マクロ、undoツリーが自然に成立することを最大の価値とする。

![vink でロゴを描く様子。ペン先と ink を紺で描き、v と f のヒントでペン先と i を選んで朱色に塗り替える](docs/logo.gif)

上のロゴを vink で描いているところ。右下に出ているのが打ったキー。
`4gg10|` のように行と列を指定して飛び、`F` でペン先の先端に吸い付けて切れ込みを引き、n と k は一回の作図で描いてまとめている。
全部を紺で描いてから、`v` と `f` のヒントでペン先と i の点を選んで `:fill`、`gv` で選び直して i の縦棒を足し `:stroke` で朱色に塗り替えている。

![vink のデモ。家を描いて矩形選択でヤンクし、p と . で2回貼り、undo / redo してから1軒を回して SVG に書き出す](docs/demo.gif)

こちらは編集の文法の例。
家を描き(`R` で矩形、`P` で屋根のパス)、`<C-v>` で囲んで `y`、`p` で貼ってから `.` でもう一度貼る。
`u` / `<C-r>` で行き来したあと、1軒を `<C-v>` で選んで `R15l` で回し、`:w` で SVG に書き出している。

Rust + [vello_cpu](https://github.com/linebender/vello) + [softbuffer](https://github.com/rust-windowing/softbuffer) + [winit](https://github.com/rust-windowing/winit) で実装している。
描画は CPU で行うので GPU は要らない。Linux と Windows の両対応を要件としている。

## できること

- **描く**: 直線、曲線、矩形、楕円、文字 (日本語を含む)。画像 (PNG / JPEG) の配置と、写すための下敷き
- **選んで編集する**: `w` `b` `f` でオブジェクトへ飛び、`d` `y` `c` `p` や `v` で編集する。移動・拡大縮小・回転、パスの頂点と制御点の編集もできる
- **繰り返す・戻す**: ドットリピート、マクロ、undoツリー
- **まとめる**: グループとレイヤー (隠す、ロック、並べ替え)
- **保存する**: SVG の書き出しと読み込み
- **拡張する**: Lua の設定ファイルで、キー割り当て、`:` コマンド、ポップアップの窓を足せる

まだ 1.0 の前なので、キーや設定ファイルの書き方は変わることがある。
これまでの歩みと今後の構想は [vink-spec.md](vink-spec.md) の §7 と §8 にある。

## 使い方

起動するとノーマルモードで始まる。まずはこれだけで一通り描ける。

| キー | 動作 |
|---|---|
| `h` `j` `k` `l` | カーソルを動かす。`10j` のように回数を付けられる |
| `i` | 描き始める。動かして `Space` で点を確定し、`ESC` で終える |
| `R` / `E` / `B` / `P` | 描いている途中に、矩形 / 楕円 / 曲線 / 直線へ切り替える |
| `f` | ラベルを選んでオブジェクトへ飛ぶ |
| `dd` / `yy` / `p` | 削除 / ヤンク / 貼り付け |
| `u` / `Ctrl-r` | undo / redo |
| `:w file.svg` / `:q` | 保存 / 終了 |

すべてのキー、`:` コマンド、設定ファイルの書き方は [docs/manual.md](docs/manual.md) にある。

## 入手

タグを打つと [Releases](https://github.com/kienn-HCl/vink/releases) に Linux と Windows のバイナリが出る。
展開して `vink`(Windows は `vink.exe`)を実行すればよい。
フォントは実行ファイルに埋め込んであるので、別途入れるものはない。

落ちたときは、実行ファイルの隣に `vink-panic.log` ができる。
そこに書けない場所へ置いている場合は一時ディレクトリ(Windows なら `%TEMP%`)に出る。
不具合を報告するときは、その中身を添えてもらえると助かる。

## ビルドと実行

Nix flake で開発環境を管理している。

```sh
nix develop -c cargo run     # 実行
nix develop -c cargo test    # テスト (GPU不要)
nix develop -c cargo build   # ビルド
```

Nix を使わない場合は、rustup があれば `rust-toolchain.toml` に書いた版の Rust が自動で入る。Linux では winit / softbuffer が実行時に読む Wayland か X11 のライブラリ (libwayland-client、libxkbcommon、libX11、libxcb など) が要る。

## ドキュメント

- [docs/manual.md](docs/manual.md)：使い方。キーと `:` コマンドの一覧、設定ファイル
- [vink-spec.md](vink-spec.md)：仕様書。設計判断はすべてここが正となる
- [CLAUDE.md](CLAUDE.md)：開発ガイド。モジュール構成、環境の注意点
- [docs/development-history.md](docs/development-history.md)：技術選定の経緯と実装の記録
- [docs/testing.md](docs/testing.md)：テストを足すとき・消すときの方針
- [docs/refactoring.md](docs/refactoring.md)：コードを整理するときの方針

## ライセンス

[MIT](LICENSE)。

同梱フォント `assets/DejaVuSansMono.ttf` は DejaVu Fonts。
ライセンスは [assets/DejaVuSansMono.LICENSE](assets/DejaVuSansMono.LICENSE) を参照。
同梱フォント `assets/NotoSansJP-Regular.otf` は [Noto Sans JP](https://github.com/notofonts/noto-cjk) (SIL Open Font License 1.1)。
ライセンスは [assets/NotoSansJP.LICENSE](assets/NotoSansJP.LICENSE) を参照。
