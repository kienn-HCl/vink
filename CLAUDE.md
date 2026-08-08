# vink 開発ガイド

## 原則

- **vink-spec.md が正**。仕様と実装が食い違ったら仕様書に従う。
- 仕様にない判断をしたら vink-spec.md の §9(設計の記録)に追記する。「何を決めたか」と
  「なぜか」だけを簡潔に。経緯は git にあるので書かない。

## 技術スタック決定: vello + winit(2026-08-02)

§2の判断課題「vello+winit か egui か」は、両方で「ウィンドウを開いて線を1本描く」
素振りを行い **vello + winit** に決定した。

比較結果(clean build / debug / 同一マシン、どちらも線1本の描画を実機確認済み):

|  | vello 0.9 + winit 0.30 | eframe 0.35 (egui) |
|---|---|---|
| 最小コード | 165行(surface管理+手動blitが必要) | 22行 |
| クリーンビルド | 38秒 / target 1.3GB | 65秒 / target 2.1GB |
| Linux/Windows対応 | winit+wgpuで両対応、追加の手間なし | 同左(eframeもwgpuがデフォルト)、差なし |

採用理由:

1. **描画モデルの親和性**: vello Scene + kurbo は仕様指定のジオメトリ(kurbo)・
   SVG入出力(当時は usvg/resvg を想定していた。同じlinebenderファミリー)に直結する。
   eguiだと kurboベースのドキュメントモデルから egui::Shape への変換層が常に必要になる。
   (usvg は M6 で外したが、SVG 入出力を kurbo の `to_svg` / `from_svg` で直接扱えるという
   親和性はむしろ強まった)
2. **入力の素直さ**: vinkのUIはキャンバス+ステータスラインのみでウィジェットが
   ほぼ不要。§5のキー入力ステートマシンには winit の生キーイベントを直接流すのが
   素直。eguiは即時モードUIの入力抽象を挟むことになる。
3. **ビルドが軽い**: eframeは wgpu+glow+accesskit 等を引き込み、クリーンビルドが
   1.7倍遅く target も大きい。
4. vello側のボイラープレート165行は初回のみの固定費(公式 examples/simple 由来の骨格)。

既知のコスト・リスク:

- velloはAPIの破壊的変更が続いている(`render_to_surface` は廃止済み →
  `render_to_texture` + `TextureBlitter` で手動blit)。バージョンは固定し、
  更新時は公式 examples/simple を参照する。
- テキスト描画はvello単体ではできない。**M1で決定: skrifa で字形IDと送り幅を引き、
  `Scene::draw_glyphs` に渡す。フォント (DejaVu Sans Mono) は `assets/` に置いて
  バイナリに埋め込む。** parley は入れていない — ステータスラインは等幅ASCIIしか
  出さず、整形は送り幅の積算で足りるため。日本語表示や本文組版が必要になったら
  parley を検討する。
- 開発速度が出なければeguiへ切り替えてよい(仕様§2の退路は維持)。

## 実装状況

- **M1 (骨格) 完了** — グリッド付きキャンバス、ノーマルモードの hjkl カーソル移動
  (カウント対応)、ステータスライン。
- **M2 (描く) 完了** — ドローモード(頂点方式: hjkl は移動のみ、`Space` で頂点、
  `Enter` 確定+続行、`ESC` 確定)、SVG 書き出し (`:w` `:wq` `:q` `:q!`)。
  繋がった1本のパスが1オブジェクト。
- **M3 (編集の文法) 完了** — オブジェクトモデル、`w`/`b` モーション、
  オペレータ `d` `y` と `dd` `yy` `x`、ペースト `p` `P`、undoツリーと `u` / `<C-r>`。
- **M4 (選択と変形) 完了** — ビジュアル2種 (`v` 通過式 / `<C-v>` 矩形の完全包含)、
  変形 `m` `s` `r` と対象中心版 `S` `R`、`:set grid` `:resize` `:move` `:scale` `:rotate`。
  オペレータ (`d` `y`) の目的語は通過ルール(移動線分が掠めたオブジェクト)で決まる。
  変形は目的語を取らない「変形動詞」で、押した瞬間に暗黙の対象を掴む (§4.1)。
- **M5 (vimの果実) 完了** — ドットリピート (`.`)、マクロ (`q<reg>` `@<reg>`
  `<count>@<reg>`)、ヒントジャンプ (`f` でオブジェクトへ)、相対目盛り (`:set ruler`)。
- **M6 (仕上げ) 完了** — `gv`、スタイル指定 (`:fill` `:stroke`)、SVG 読み込み
  (`:e` `:e!` `:enew`)、図形挿入 (ドローモードの `R` 矩形 / `C` 楕円)。
  矩形と楕円はパスに畳まず `Shape::Rect` / `Shape::Ellipse` として保持し、
  SVG へ `<rect>` `<ellipse>` として書き出す。読み込みは usvg ではなく自前
  (roxmltree + `BezPath::from_svg`) — 理由は仕様書 §9 の「SVG 入出力」。
- **MVP (M1〜M6) 完了。次は M7 以降。** 仕様書 §7 の「MVP のあと」に M7〜M13 を置いた。
  順に、操作の詰め / ビュー(ズーム)/ 配布(CI とバイナリ)/ 設定と拡張 /
  グループ / 画像 / テキスト。まだ実装していないものは §1〜§6 の本文に
  マイルストーン番号を添えてある。先の設計は §9 の「M10 の設計」以降。
  M7 で `:set grid=N` が `:set gridwidth=N` に変わり、変形と図形挿入の `ESC` が
  取消から確定に変わる。

### モジュール構成

| パス | 役割 |
|---|---|
| `src/mode.rs` | モード定義 (§4) |
| `src/input/key.rs` | キーの内部表現と vim風記法 (`gg`, `<C-v>`, `<Esc>`) の相互変換 |
| `src/input/command.rs` | モーション・オペレータ・確定コマンドの語彙 (§4.1) |
| `src/input/keymap.rs` | モード別キーマップ表 (§5) |
| `src/input/parser.rs` | `[count][operator][count][motion]` のステートマシン (§5) |
| `src/input/from_winit.rs` | winit のキーイベントを内部表現に落とす境界 |
| `src/document.rs` | ドキュメントモデル。レイヤーとオブジェクト、z順、当たり判定 (§3.1) |
| `src/history.rs` | 編集コマンドと undoツリー (§3.1) |
| `src/hint.rs` | ヒントジャンプのラベル生成と状態 (§4.1 の `f` / `F`) |
| `src/svg.rs` | SVG の書き出しと読み込み (§4.4 の `:w` と `:e`)。どちらも自前 |
| `src/editor.rs` | エディタ状態 (カーソル・作図中のパス・コマンドライン) とコマンド適用 |
| `src/render/` | vello シーンの組み立て (§6)。`text.rs` は埋め込みフォント描画 |
| `src/app.rs` | winit イベントループと vello レンダラの結線 |

拡張の勘所:

- **キー割り当てを増やす** → `keymap.rs` の `NORMAL_MODE` 表に `("記法", Bind::…)` を
  1行足す。ハードコードせず表から構築しているので、将来 TOML 設定ファイル (§8) に
  移すときも `Key::parse_seq` がそのまま入口になる。
- **新しいモードを実装する** → `Keymap::build_default` にそのモードの表を追加する。
  未登録のモードは空の表を返すので、実装前でも安全に遷移できる。コマンドラインモードだけは
  文字入力そのものを受けるため表を持たず、`Editor::feed_command_line` が直接処理する。
- **同じキーをモードごとに違う意味にする** → 表を分けるだけでよい。モーションはどのモードでも
  「ただ移動する」だけで副作用を持たせない。ドローモードで線になるのは `Space` で頂点を
  打った瞬間 (`Editor::place_vertex`)。
- **`:` コマンドを増やす** → `Editor::execute` の match に腕を足す。
- **オブジェクトの指し方を増やす** → `Editor::motion_path` に経路を足せば、`w`/`b` と
  同じように通過ルールが効く。選択もオペレータの目的語も同じ経路から決まる。
- **ドキュメントを変える操作を足す** → `history.rs` の `CommandKind` に variant を足し、
  `apply` / `revert` を書く。エディタ側は `History::push` を呼ぶだけでよく、undo/redo は
  自動的に効く。ドキュメントを直接書き換えると履歴に乗らないので、必ずコマンド経由にする。
- **文法の語を増やす** → `command.rs` に variant を足す。オペレータとモーションは
  型で分かれており、パーサ側の変更は不要。
- `Motion` / `Target` / `SimpleAction` には M2〜M5 用の variant が既に入っている
  (`#[allow(dead_code)]` に理由を書いてある)。実装時はその allow を外す。

依存を足す前に: vello / winit / skrifa の実際のAPIは
`~/.cache/vink/cargo/registry/src/` 下のソースで確認するのが速い。
このリポジトリで使っているバージョンは crates.io のドキュメントより新しいことがある。

## 環境・コマンド

Nix flakeで環境管理(rustupは使わない)。すべて `nix develop` 経由で実行する。

- ビルド: `nix develop -c cargo build`
- 実行: `nix develop -c cargo run`
- テスト: `nix develop -c cargo test`
- lint / fmt: `nix develop -c cargo clippy --all-targets` / `nix develop -c cargo fmt`

テストはGPU不要(パーサ・キーマップ・カーソル移動・フォント読み込み・シーン組み立て)
なので、CIやヘッドレス環境でもそのまま走る。

### ホストの rustup と混ざらないようにしている

devShell は `CARGO_HOME` を `$XDG_CACHE_HOME/vink/cargo` に振り替える
(flake.nix の shellHook)。cargo はサブプロセスの PATH 先頭に `$CARGO_HOME/bin` を
足すため、これが `~/.cargo` のままだとホストの rustup shim が先に見つかり、
`cargo clippy` が devShell ではなく rustup 側の古いツールチェーンで走ってしまう
(実際に rustc 1.87 が使われ、vello の MSRV 1.88 に引っかかって止まった)。

### 非NixOSホストでのGPU注意

- devShell は `LD_LIBRARY_PATH` に nix のランタイムライブラリ + ホストのライブラリパス
  を設定する(flake.nix の shellHook)。GPUドライバ(Vulkan ICDの実体)は nixpkgs 側で
  供給できないため。外すと `FailedToCreateSurfaceForAnyBackend` で surface生成に失敗する。
- **このパスはディストリ依存**。既定は Fedora/RHEL 系の `/usr/lib64`。
  Debian/Ubuntu 系なら `/usr/lib/x86_64-linux-gnu` に読み替える。NixOS では不要。
- 副作用として cargo が `libcurl.so.4: no version information available` と警告するが
  無害(ネットワーク動作確認済み)。
- 起動時の `Xlib: extension "GLX" missing` 警告も無害(Wayland/Vulkanで動作する)。
