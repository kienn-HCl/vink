# vink 開発ガイド

## 原則

- **vink-spec.md が正**。仕様と実装が食い違ったら仕様書に従う。
- 仕様にない判断をしたら vink-spec.md の §9(設計の記録)に追記する。「何を決めたか」と
  「なぜか」だけを簡潔に。経緯は git にあるので書かない。

## 技術スタックの要点

選定の経緯と比較は [docs/development-history.md](docs/development-history.md)、設計の理由は仕様書 §9。

- 描画は vello_cpu で Pixmap に描き、softbuffer で winit のウィンドウへ転送する。GPU は使わない。
  描画先は `render/frame.rs` の `Frame` が包んでいる。
- 設定と拡張は mlua (Lua 5.4、`vendored`)。内部の型 (`Action` など) はスクリプトに見せない。
- vello_cpu と parley は API の破壊的変更が続いているので、版を固定する。
- `Cargo.toml` の `[profile.dev.package."*"]` (debug でも依存を最適化) は外さない。外すと 1コマ 0.5 秒かかる。

## 実装状況

M1〜M15 まで実装済み (M9 で配布を開始)。マイルストーンごとに何をどこへ入れたかは
[docs/development-history.md](docs/development-history.md) の「実装状況」にある。既存の機能を直す前に、
その機能の名前やキーで検索して該当の項だけ読む。新しく入れたものの記録もそちらへ足し、ここには書かない。

### モジュール構成

| パス | 役割 |
|---|---|
| `src/mode.rs` | モード定義 (§4) |
| `src/input/key.rs` | キーの内部表現と vim風記法 (`gg`, `<C-v>`, `<Esc>`) の相互変換 |
| `src/input/command.rs` | モーション・オペレータ・単発の動作の語彙 (§4.1) と、それをまとめた公開の操作 `Action` (§5) |
| `src/input/keymap.rs` | モード別キーマップ表 (§5) |
| `src/input/parser.rs` | `[count][operator][count][motion]` のステートマシン (§5) |
| `src/input/from_winit.rs` | winit のキーイベントを内部表現に落とす境界 |
| `src/document/` | ドキュメントモデル (§3.1)。`mod.rs` がドキュメント本体と居場所、`shape.rs` が図形の種類と変換、`object.rs` が葉の代表点・注目点・距離、`tree.rs` がグループと剛体変換、`leaf.rs` がキャンバス座標で読む窓口 `Leaf` と z順の辿り、`grouping.rs` が消す・束ねる・ほどくときの居場所、`style.rs` が線と塗り |
| `src/history.rs` | 編集コマンドと undoツリー (§3.1)。未保存の判定もここ (保存した時点のノードとの比較) |
| `src/text.rs` | 本文の整形 (M13)。parley でフォントを選んで字を並べ、結果を覚えておく。同梱フォントと OS のフォントの一覧 |
| `src/image.rs` | 画像のデータ (§3.1、M12)。PNG / JPEG を読み、元のバイト列と描画用の `Pixmap` を持つ。data URI との変換 |
| `src/hint.rs` | ヒントジャンプのラベル生成と状態 (§4.1 の `f` / `F`) |
| `src/svg/` | SVG の書き出し (`write.rs`、§4.4 の `:w`) と読み込み (`read.rs`、`:e`)。どちらも自前。`mod.rs` がファイルの入口 |
| `src/safe_write.rs` | ファイルの保存。一時ファイルに書いてから置き換える (§9) |
| `src/cmdline.rs` | コマンドラインの入力状態 — 履歴と補完 (§4.4) |
| `src/view.rs` | ズームとパン。キャンバス座標と画面座標の対応 (§4.1 の `zz` `zi` `zo`) |
| `src/editor/mod.rs` | エディタ状態と `Editor::run(Action)`。モードとその状態 (作図中の点列・選択集合・変形の量・コマンドラインの戻り先) は `ModeState` 1つにまとめてある。編集を履歴に積む入口 `Editor::commit`、カーソル移動、ビューもここ |
| `src/editor/hint.rs` | ヒントジャンプ (§4.1 の `f` / `F`)。候補を集めて出し、選ばれたものへ移る |
| `src/editor/jump.rs` | ジャンプリスト (§4.1 の `<C-o>` / `<C-i>`) |
| `src/editor/selection.rs` | 対象の決め方 (§3.2)。カーソル直下・通過ルール・ビジュアルの選択集合と `TargetPolicy` |
| `src/editor/edit.rs` | オペレータ・ペースト・`.`・マクロ・undo とレジスタ (§4.1) |
| `src/editor/transform.rs` | 変形 (§4.1 の `m` `s` `r` `S` `R`)。プレビューの重ね描きと確定 |
| `src/editor/draw.rs` | ドローモード (§4.2) の作図状態と確定。パスへの描き足し (`a`) と図形の描き直し (`c`) もここ |
| `src/editor/points.rs` | 点の編集 (§4.7、M14)。パスの頂点と制御点を掴んで動かす状態と確定 |
| `src/editor/segment.rs` | `~` (§4.1、M14)。区間の直線と曲線の切り替え |
| `src/editor/typing.rs` | テキストモード (§4.6、M13) の打っている途中の文字と確定、既にある文字の書き換え (`a` `c`)、文字のペン |
| `src/editor/popup.rs` | ポップアップと色選択 (§4.5、§6、M15)。Lua の描画コマンドの列、組み込みの色選択の窓、`vink.popup` `vink.pick_color` の本体 |
| `src/editor/lua_value.rs` | ポップアップと色選択に渡された Lua の表の読み取り (数・色・関数・キー・描画コマンド) |
| `src/editor/ex/` | `:` コマンド (§4.4)。`mod.rs` が登録表 `EX_COMMANDS` と行の入力・実行、`set.rs` が `:set` の設定の登録表、ほかは処理 (`file.rs` `canvas.rs` `object.rs` `layer.rs`)、`value.rs` が引数の読み方 |
| `src/editor/script.rs` | 設定ファイルと拡張 (§4.5)。Lua の状態 `Script`、`vink.*` の本体、ユーザー定義コマンドの実行、`:source` |
| `src/editor/tests/` | エディタのテスト。打鍵を流して振る舞いを確かめる。機能ごとにファイルを分け、共通の部品は `mod.rs` |
| `src/test_support.rs` | モジュールをまたぐテストの部品 (`feed`、一時フォルダの `TempDir`) |
| `src/render/` | 画面の描画 (§6)。`mod.rs` が描く順、`canvas.rs` がキャンバス面の中身 (紙とグリッド、下敷き、図形、打っている途中の文字)、`overlay.rs` が図形に重ねる印 (カーソル、選択、目盛り、ヒント、編集中の点)、`popup.rs` がポップアップの窓、`status.rs` がステータスラインと補完候補、`theme.rs` が配色、`frame.rs` が vello_cpu の描画先、`text.rs` がステータスラインの文字 (英字は DejaVu、ほかは同梱の Noto Sans JP)、`snapshot.rs` が描画のスナップショットテスト |
| `src/pointer.rs` | マウスのイベントをパンの量とズームの段数に直す (§6)。winit のウィンドウ無しで試せる |
| `src/app.rs` | winit イベントループと、描いたピクセルを softbuffer でウィンドウへ出す結線 |
| `src/ime.rs` | コマンドラインを抜けるときに IME の日本語入力をオフにする (M13)。fcitx5 (`fcitx5-remote -c`) と Windows (IMM) |
| `src/panic_log.rs` | 落ちたときの内容を `vink-panic.log` に残す (§9 の配布) |

コードを分ける・まとめる・残すの判断は [docs/refactoring.md](docs/refactoring.md)。

拡張の勘所:

- **キー・`:` コマンド・設定を足したり変えたりしたら** → [docs/manual.md](docs/manual.md) の表も直す。README には紹介だけを置く。
- **キー割り当てを増やす** → `keymap.rs` の `NORMAL_MODE` 表に `("記法", Bind::…)` を
  1行足す。オペレータの目的語 (`ag` のような) はノーマルでオペレータを打ったあとにだけ引く `OPERATOR_PENDING` に足し、
  オペレータそのものは両方の表に足す (`dd` `cc` の重ねた形のため)。移動やビュー操作のようにどのモードでも同じ意味のものは `MOVEMENT` 表に足すと、
  ノーマル・ビジュアル・ドローの全部に入る (同じキー列がモードの表にもあれば構築時にエラー)。
  ドローモードの大文字は図形の種類に使っているので、`MOVEMENT` に大文字を足すときは避ける。設定ファイルの `vink.map` は同じ表へ
  `Keymap::bind` で `Bind::Action(Action::Ex(..))` を足す (`Key::parse_seq` が入口)。
- **エディタに操作を足す** → 外から頼める操作はすべて `Action` (`command.rs`) を通る。キー・`:`・
  `.`・マクロの再生はどれも `Editor::run` に `Action` を渡す。処理は `RunResult`
  (`Result<Option<String>, Error>`) を返し、エラーは `Err`、知らせは `Ok(Some(..))` にする。
  ステータスラインへ出すのは `Editor::feed_key` だけで、処理の途中でメッセージを書かない。
- **新しいモードを実装する** → `mode.rs` の `Mode` と `editor/mod.rs` の `ModeState` に variant を
  足し、そのモードのあいだだけ要る状態は `ModeState` の中に持たせる (Editor に `Option` の
  旗を足して手で同期しない)。`Keymap::build_default` にそのモードの表を追加する。
  未登録のモードは空の表を返すので、実装前でも安全に遷移できる。コマンドラインモードと
  テキストモードは文字入力そのものを受けるため表を持たず、`Editor::feed_command_line` / `Editor::feed_typing` が
  直接処理する。字を受けるモードを足したら `Editor::accepts_text` にも足す (IME の開け閉めがこれを見る)。
- **座標系に気をつける** → `Object` の幾何は自分の座標系 (親のグループの内側)、`Document::leaves` /
  `Document::leaf` が返す `Leaf` の幾何はキャンバス座標。エディタは `Leaf` を通して読み、当たり判定では
  `Leaf::to_local` でカーソルのほうを内側へ移す。z順の通し番号は外へ出さず、ID で指して `next_leaf` /
  `prev_leaf` / `in_z_order` で順序を得る。
- **オブジェクトを対象に取る操作を足す** → `self.resolve(TargetPolicy::…)?` で対象 (`Vec<ObjectId>`、z順) を求める。
  `Implicit` はビジュアルからなら選択集合、ノーマルからならカーソル直下、`UnderCursor` は
  カーソル直下だけ。対象が無ければ `Err` が返るので、`?` で何も変えずに戻る。
  成功したら `consume_selection` でビジュアルを終える。
- **同じキーをモードごとに違う意味にする** → 表を分けるだけでよい (`MOVEMENT` には入れない)。モーションはどのモードでも
  「ただ移動する」だけで副作用を持たせない。ドローモードで形が確定するのは `Space` を
  打った瞬間 (`Editor::place_vertex`)。
- **描けるものの種類を増やす** → `command.rs` の `DrawKind` に variant を足し、
  `editor/draw.rs` の `shape_between` に「2点からどんな形を作るか」を書く (パスに繋がる線の種類なら `is_line` と `append_segments`)。作図状態は
  「確定した点の列 + 各点の種類」なので、候補の表示も取り消しも自動的に効く。
- **ビューの操作を増やす** → `command.rs` の `ViewAction` に variant を足し、`editor/mod.rs` の
  `apply_view` に腕を足す。座標変換は `view.rs` に閉じていて、描画もエディタも同じ式を引く。
- **スクリプトに関数を足す** → まず「`:` コマンドを足せば `vink.ex` から呼べる」で済まないか考える
  (境界は `:` の文字列で、内部の型を見せない。§9)。足すなら `editor/script.rs` の `PRELUDE` の
  `vink = { ... }` に `api("名前")` を1つ足し、`Editor::call_api` に同じ名前の腕を書く。引数は
  `lua.unpack_multi` で受け、失敗は英字の `Err(String)` で返す (前置きが呼んだ行の位置を付けて
  Lua のエラーにする)。ホスト関数の中では `&mut self` がそのまま使える。スクリプトの実行中は
  `script_depth > 0` で、`consume_selection` はこの間何もしない。
- **ポップアップで一覧や選択の UI を作る** → `vink.popup` (§4.5) に `render` (描画コマンドの列を返す) と
  `keys` を渡す。コールバックはユーザーコマンドと同じく undo 1回にまとまる。読み取りは `vink.layers` /
  `vink.history` の表で、見本は `docs/init.lua` の `:Layers` `:History` (テストもこのファイルを読む)。
- **`:` コマンドを増やす** → `editor/ex/mod.rs` の `EX_COMMANDS` に名前・引数の種類 (`ArgKind`)・
  処理を1行足す。実行も補完もこの表を引くので、ほかに書き足す所は無い。暗黙の対象を変える
  編集なら `repeatable: true` にすると、成功したときに行ごと `.` の対象として覚える。`:set` の設定は
  値を取るものが `editor/ex/set.rs` の `VALUE_SETTINGS`、真偽のものが `Display::ALL` (`zr` `zg` と同じ処理を通る)。
- **オブジェクトの指し方を増やす** → `Editor::motion_path` に経路を足せば、`w`/`b` と
  同じように通過ルールが効く。選択もオペレータの目的語も同じ経路から決まる。
- **ドキュメントを変える操作を足す** → 既存のオブジェクトの中身 (形・スタイル) を変えるだけなら、
  変える前と後の節 (`Node`。グループなら子ごと) を `CommandKind::Replace { before, after }` に入れて
  `Editor::commit` を呼ぶ (1つだけなら `Editor::commit_replace`)。undo は前のスナップショットを書き戻すだけなので、逆操作は書かなくてよい。
  追加・削除・並び替え・キャンバスのように形の違う編集だけ `CommandKind` に variant を足して `apply` /
  `revert` を書く。追加と削除の居場所は「親の ID + 親の中の位置」(`Placement`)。足すときは
  `Document::append_placements` (今のレイヤーの末尾、キャンバス座標の節を内側へ移す)、消すときは
  `Document::placements_for_delete` (空になるグループはグループごと) で作る。ドキュメントを直接書き換えると履歴に乗らず、未保存の判定 (履歴の保存した時点と
  現在位置の比較) にも乗らないので、必ずコマンド経由にする。
- **確定前の見た目を出す** (変形のプレビューのような) → ドキュメントには書かず、エディタが
  ドキュメントの複製に書き込んで持ち、`Editor::visible_leaves` がそちらを辿る (グループを差し替えても中身ごと見える)。
- **グループを作る・ほどく** → `Document::grouping` / `Document::ungrouping` が居場所を作り、エディタは
  `Delete` と `Insert` を `CommandKind::Group` に包んで1回で積む (`Editor::group_objects`)。グループを対象に取る
  操作は `Document::outermost` で「グループとその中身」の重複を落としてから扱う。
- **ヒントで指すものを増やす** → `src/hint.rs` の `HintTarget` に variant を足し、
  `Editor::take_hint` (`src/editor/hint.rs`) に着地の仕方を書く。ラベルの振り方と入力は `HintState::labeled` が共通で持つ。
  図形の注目点 (`F` の候補) を変えるなら `Object::snap_points`。
- **文法の語を増やす** → `command.rs` に variant を足す。カウントを使うかを `uses_count` に書く (使わない語に付けるとパーサがエラーにする)。オペレータとモーションは
  型で分かれており、パーサ側の変更は不要。オペレータが量を持つなら (`>` `<` の段数)、
  `Action::Operate` の `count` を使う。目的語を省いた形 (`3>>`、ビジュアルの `3>`) の
  カウントがそこに入り、モーションを取ったときは 1 になる。処理は `editor/edit.rs` の
  `apply_operator` に腕を足す。

依存を足す前に: vello_cpu / softbuffer / winit / skrifa / mlua / parley の実際のAPIは
`~/.cache/vink/cargo/registry/src/` 下のソースで確認するのが速い。
このリポジトリで使っているバージョンは crates.io のドキュメントより新しいことがある。

## 環境・コマンド

Nix flakeで環境管理(rustupは使わない)。すべて `nix develop` 経由で実行する。
Nix 本体は、RHEL 系なら EPEL の `nix` `nix-daemon` `nix-system` で入る。flakes は既定で
オフなので、`/etc/nix/nix.conf` に `experimental-features = nix-command flakes` を書く。

- ビルド: `nix develop -c cargo build`
- 実行: `nix develop -c cargo run`
- テスト: `nix develop -c cargo test`。足すとき・消すときの方針は [docs/testing.md](docs/testing.md)
- lint / fmt: `nix develop -c cargo clippy --all-targets` / `nix develop -c cargo fmt`

テストはGPU不要(パーサ・キーマップ・カーソル移動・フォント読み込み・描画)
なので、CIやヘッドレス環境でもそのまま走る。描画は CPU なので、エディタにキーを流して
描いた絵を `tests/snapshots/` の期待画像と比べるテスト (`src/render/snapshot.rs`) もある。
見た目を意図して変えたら `VINK_UPDATE_SNAPSHOTS=1 nix develop -c cargo test snapshot` で
期待画像を描き直し、差分の画像を目で確かめてからコミットする。食い違ったときの実際の絵は
`target/snapshots/` に出る。

1コマの描画時間は `nix develop -c cargo test --release -- --ignored --nocapture 描画時間` で測れる
(オブジェクト 1000 個、拡大、細かいグリッド)。

CI (`.github/workflows/ci.yml`) は nix ではなく rustup を使う。Windows で nix が
使えないので両OSを同じ土俵に乗せている。手元で `cargo clippy --all-targets -- -D warnings`
まで通しておけば CI で落ちない。

Rust の版は `rust-toolchain.toml` で固定している。CI は rustup がこのファイルを読み、
devShell は flake.nix の rust-overlay が同じファイルを読む。以前は CI だけ最新 stable で、
手元に無い新しい clippy リントで落ちた (`chunks_exact_to_as_chunks`)。上げるときは
`rust-toolchain.toml` の1行を変え、clippy の新しい指摘をまとめて直す PR にする。
flake は git に載っているファイルしか見ないので、新しいファイルは `git add` してから
`nix develop` する。

### 実機での動作確認

見た目と手触りは自動テストで押さえられないので、動かして確認する。
`tools/drive.sh` が、動いている vink にキーを送ってウィンドウを画像として取り出す。

```sh
nix develop -c cargo build
nix develop -c ./target/debug/vink &          # 起動しておく
nix develop -c tools/drive.sh out i 6l @space R 5l3j @space @Escape
```

- 第1引数が出力名、以降が送るキー。`@名前` は特殊キー (`@Return` `@Escape` `@space`
  `@Tab` `@BackSpace` `@Up` `@Down`)、`^文字` は Ctrl 修飾 (`^o` で Ctrl-O)。
  それ以外は文字列としてそのまま打たれる。
- 出力は `$VINK_SHOT_DIR` (既定は `/tmp/vink-shots`) に2枚。ウィンドウ全体と、
  キャンバスとステータスラインだけを切り出したもの。後者のほうが読みやすい。
  `$TMPDIR` にしないのは、nix develop が一時ディレクトリに差し替え、抜けると消えるため。
- `--video` を出力名の前に付けると、打鍵の様子を `<名前>.mp4` に録る (wf-recorder)。
  打ったキーは右下に字幕で焼き込まれる。同じ内容の可逆版 `<名前>.mkv` もでき、GIF などへ
  変換するときはそちらを元にする (非可逆を二度通すと、前の絵の残像が残る)。
  中身を確かめるなら `ffmpeg -i x.mp4 -vf "fps=1,scale=320:-1,tile=4x2" -frames:v 1 sheet.png`
  で1枚に並べると読みやすい。
- キーは引数1つずつ送り、vink が描き終えて画面が落ち着くのを待ってから次へ進む
  (ヘッドレスの sway では画面を撮り比べて判定する)。字幕は各引数を打ち始めた実際の時刻に出す。
  時間を決め打ちで流し込むと、描画の遅い環境 (GPU 版を lavapipe で動かしていた頃は
  1コマ 100ms 以上) では描画が追いつかず、字幕が画面より何秒も先に進んだ。
- 間合いは環境変数で変える。`VINK_KEY_DELAY` (描き終えてから次の引数までの間、既定 300ms)、
  `VINK_CHAR_DELAY` (文字列の1文字ごとの間、既定 60ms)、`VINK_VIDEO_TAIL`
  (最後の状態を見せる秒数、既定 1)。
- 次に描くものの色と太さ (ペン) は `:set fill=` `:set stroke=` `:set strokewidth=` で変える。
  `:fill` `:stroke` は既にあるオブジェクト用で、ノーマルモードではカーソル直下に効き、
  対象が無ければエラーになる。`tools/logo.sh` がその書き方の例。
- 撮る直前にフォーカスが vink にあるか確かめて、違えば失敗する。これが無いと
  隣のウィンドウを撮って「動いていない」と誤診する。実際にやらかした。
- 相手にするコンポジタは2つ。`tools/headless.sh` のヘッドレス sway が動いていればそちら、
  なければデスクトップの niri (`niri msg`)。他のコンポジタなら `drive.sh` 冒頭の関数群を足す。
- `wtype` を起動するたびに sway では最初の1打鍵が落ちるので、毎回先頭で Shift を空打ちしている。

書き出した SVG を確かめるほうが確実な場面も多い。`:w! /tmp/x.svg` して中身を読む。
`:enew!` して `:e` で開き直し、`:w` した結果と差分を取れば往復も確かめられる。

#### 画面の無いマシンで (ヘッドレス)

```sh
nix develop -c cargo build
nix develop -c tools/headless.sh start     # ヘッドレス sway + vink
nix develop -c tools/drive.sh --video out i 6l @space @Escape
nix develop -c tools/headless.sh stop      # restart で状態をまっさらにして起動し直す
```

- vink は CPU で描いて共有メモリ (wl_shm) で渡すので、GPU もドライバも要らない。
  sway は `WLR_RENDERER=pixman` で動かしている。
- vink は起動したまま状態を持ち越すので、前回の作図が残る。比べたいときは `restart`。
- 設定ファイルを試すときは `VINK_CONFIG=/path/init.lua nix develop -c tools/headless.sh start`。
  vink は headless.sh の環境をそのまま引き継ぐ。`restart` にも同じく付ける (付け忘れると
  `~/.config/vink/init.lua` か設定なしで起動する)。起動時の知らせは最初の打鍵で消えるので、
  キーを渡さずに `drive.sh 名前` だけで撮る。

#### IME (fcitx5 + Mozc) を試す

- Mozc のサーバは root だと起動しないので、一般ユーザーで sway・fcitx5・vink を動かす。fcitx5 には
  D-Bus のセッションが要る (`dbus-daemon --session --fork --address=unix:path=$XDG_RUNTIME_DIR/bus`)。
- sway 1.9 では、fcitx5 より先に起動していた vink には IME が届かない。fcitx5 を先に起動し、そのあと vink を起こす。
- `~/.config/fcitx5/profile` に keyboard-us と mozc を並べ、コマンドラインで `Ctrl+Space` を送って Mozc に切り替える。
  打鍵は `VINK_PRELUDE_KEY=Hyper_L tools/drive.sh ...` (Shift の空打ちで Mozc が英数に切り替わるため)。
- sway 1.9 は候補窓 (input popup) を出さないので、候補窓の位置は確かめられない。
- 日本語入力がオンかオフかは `fcitx5-remote` (2 がオン、1 がオフ) で見られる。コマンドラインを抜けたあと 1 になっていれば `src/ime.rs` が効いている。

### ホストの rustup と混ざらないようにしている

devShell は `CARGO_HOME` を `$XDG_CACHE_HOME/vink/cargo` に振り替える
(flake.nix の shellHook)。cargo はサブプロセスの PATH 先頭に `$CARGO_HOME/bin` を
足すため、これが `~/.cargo` のままだとホストの rustup shim が先に見つかり、
`cargo clippy` が devShell ではなく rustup 側の古いツールチェーンで走ってしまう
(実際に rustc 1.87 が使われ、vello の MSRV 1.88 に引っかかって止まった)。

### 非NixOSホストで

- devShell は `LD_LIBRARY_PATH` に nix のランタイムライブラリ (wayland・xkbcommon・X11 系) を
  入れる (flake.nix の shellHook)。winit と softbuffer はこれらをリンクせず dlopen するため。
- GPU を使わないので、ホストのライブラリパス (`/usr/lib64` など) は足さない。以前は Vulkan
  ドライバのために足していて、ホストの glibc が古いとシェル内のコマンドが落ちた。
