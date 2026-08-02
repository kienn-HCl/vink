# vink

vim + ink。
vim的なモーダル操作で描く、キーボード主体のベクターお絵かきツール。

マウスやペンを使わず、vim の「オペレータ + モーション」という文法をそのまま描画に持ち込むことを狙っている。
文法に一貫性を持たせることで、ドットリピート、マクロ、undoツリーが自然に成立することを最大の価値とする。

Rust + [vello](https://github.com/linebender/vello) + [winit](https://github.com/rust-windowing/winit) で実装している。
Linux と Windows の両対応を要件としている。

## 現在の状態

開発初期であり、M2 (描く) まで実装した。
線を引いて SVG に保存できる。

- グリッド付きキャンバスの表示
- ノーマルモードでの hjkl カーソル移動(`10j` のようなカウント前置に対応)
- ドローモードでの直線描画とペンの上げ下げ
- `:w file.svg` での保存
- ステータスライン(モード / カーソル座標 / 入力中のキーシーケンス / 直前のコマンドの結果)

次は M3 でオブジェクトモデルを整え、オペレータと undo/redo に入る。
マイルストーンの全体像は [vink-spec.md](vink-spec.md) の §7 を参照。

### 今動くキー

ノーマルモード。

| キー | 動作 |
|---|---|
| `h` `j` `k` `l` | 1グリッド移動。`10j` のようにカウントを前置できる |
| `gg` / `G` | 現在のx座標の上端 / 下端へ |
| `0` / `$` | 現在のy座標の左端 / 右端へ |
| `gg0` / `G$` | (組み合わせて)キャンバス左上 / 右下へ |
| `i` | ドローモードへ。カーソル位置から新規パスを開始する |
| `:` | コマンドラインへ |
| `ESC` | 入力中のキーシーケンスを破棄 |

ドローモード。

| キー | 動作 |
|---|---|
| `h` `j` `k` `l` | 移動しながら直線を引く。カウントを前置できる |
| `Space` | ペンの上げ下げ。上げている間は移動のみ |
| `Backspace` | 直前のセグメントを取り消す |
| `ESC` | パスを確定してノーマルモードへ戻る |

コマンドライン。

| コマンド | 動作 |
|---|---|
| `:w [file.svg]` | SVG として保存。2回目以降はファイル名を省略できる |
| `:q` / `:q!` | 終了 / 未保存の変更を破棄して終了 |
| `:wq` | 保存して終了 |

`d` `y` `m` `s` `r` などのオペレータは、文法としては解釈されてステータスラインに表示される。
ただし対象を指す仕組みが未実装のため、実行しても何も起きない。

## ビルドと実行

Nix flake で開発環境を管理している。

```sh
nix develop -c cargo run     # 実行
nix develop -c cargo test    # テスト (GPU不要)
nix develop -c cargo build   # ビルド
```

Nix を使わない場合は、Rust 1.88 以降(edition 2024、vello の MSRV)と、winit / wgpu が要求するシステムライブラリを各自で揃える。

> 非NixOSホストでは、GPUドライバ(Vulkan ICD の実体)を nixpkgs 側で供給できない。
> そのため devShell は、ホストのライブラリパスを `LD_LIBRARY_PATH` に足している。
> 既定値は Fedora/RHEL 系の `/usr/lib64` で、他のディストリでは `flake.nix` の該当箇所を読み替える。

## ドキュメント

- [vink-spec.md](vink-spec.md)：仕様書。設計判断はすべてここが正となる
- [CLAUDE.md](CLAUDE.md)：開発ガイド。モジュール構成、技術選定の経緯、環境の注意点

## ライセンス

[MIT](LICENSE)。

同梱フォント `assets/DejaVuSansMono.ttf` は DejaVu Fonts。
ライセンスは [assets/DejaVuSansMono.LICENSE](assets/DejaVuSansMono.LICENSE) を参照。
