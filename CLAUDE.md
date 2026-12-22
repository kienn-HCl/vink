# vink 開発ガイド

## 原則

- **vink-spec.md が正**。仕様と実装が食い違ったら仕様書に従う。
- 仕様にない判断をしたら vink-spec.md の §9(設計の記録)に追記する。「何を決めたか」と
  「なぜか」だけを簡潔に。経緯は git にあるので書かない。

## 描画バックエンドの移行: vello_cpu + softbuffer(2026-12-12)

M1 で採った vello (wgpu のコンピュート版) を、**vello_cpu で Pixmap に描き、softbuffer で
winit のウィンドウへ転送する**形に置き換えた。理由と測定は仕様書 §9 の「描画バックエンド」。
下の M1 の記録は、winit と linebender 系 (kurbo / skrifa) を選んだ理由としては今も有効。

- 上流は 2026-09 にコンピュート版 `vello` を research/ (experimental) へ移し、
  vello_cpu を最も成熟したものとしている。
- vink の痛みはすべて wgpu のサーフェス管理から来ていた (GPU が無いと起動できない、
  Windows の `Suboptimal` で落ちた、サーフェス Lost で panic、lavapipe で 1コマ 100ms 超)。
  CPU 描画にするとこの層がまるごと無くなる。
- 移行で触ったのは `src/app.rs` と `src/render/` だけ。描画先は `render/frame.rs` の
  `Frame` が包んでいて、`Painter` はそこへ `fill` / `stroke` / `glyphs` を積む。
- 依存クレートは debug でも最適化している (`Cargo.toml` の `[profile.dev.package."*"]`)。
  外すと vello_cpu が 1コマ 0.5 秒かかり、`cargo run` で触れなくなる。

## スクリプト言語の決定: mlua (Lua 5.4)(2026-12-13)

M10 の設定と拡張は **mlua (Lua 5.4、`vendored` で Lua 本体を同梱ビルド)** にした。Rhai と同じ最小実装を
素振りして比べた。理由は仕様書 §9 の「M10 の設計」。

- 心配していた C のビルドは Windows (MSVC) の CI でそのまま通った。バイナリの増分は +0.6〜0.7MB
  (Rhai は +3.3MB)、クリーンビルドの増分は数秒。
- スクリプトへ開くのは当初 `vink.map` `vink.command` `vink.ex` の3つで、境界は `:` コマンドの文字列。
  M15 で `vink.popup` `vink.pick_color` (描画コマンドの列) と `vink.layers` `vink.history` `vink.history_goto`
  (単純な表) を足した。内部の型 (`Action` など) は見せない。広げるのは §8 の課題。
- 結線は `src/editor/script.rs` に閉じている。`&mut Editor` は `Lua::scope` で実行中だけ貸すので
  `unsafe` は無い。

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

- velloはAPIの破壊的変更が続いている。バージョンは固定する。(この項目は
  vello_cpu への移行後も同じ。vello_cpu 0.5 も API はまだ動いている)
- テキスト描画はvello単体ではできない。**M1で決定: skrifa で字形IDと送り幅を引き、
  描画器のグリフ描画に渡す (今は vello_cpu の `glyph_run`)。フォント (DejaVu Sans Mono) は
  `assets/` に置いてバイナリに埋め込む。** ステータスラインは今もこの方式 (無い字は同梱の Noto Sans JP から引く)。
  本文の文字は M13 で parley を入れて整形している (仕様書 §9 の「M13 の設計」)。parley も 0.x で API が
  マイナー版ごとに壊れるので、版を固定している。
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
  (`:e` `:e!` `:enew`)、図形挿入。矩形と楕円はパスに畳まず `Shape::Rect` /
  `Shape::Ellipse` として保持し、SVG へ `<rect>` `<ellipse>` として書き出す。
  読み込みは usvg ではなく自前 (roxmltree + `BezPath::from_svg`、色と塗りの値は svgtypes) —
  理由は仕様書 §9 の「SVG 入出力」。
- **M7 (操作の詰め) 完了** — 変形の確定を `ESC` へ (取り消しは `u`)。矩形も回転を
  持ち `<rect transform="rotate(...)">` として出る。代表点は式で出す。
  `:set gridwidth=N` への改名とグリッド線の表示切り替え、`zr` `zg`。
  コマンドラインの履歴 (`↑` `↓` / `C-p` `C-n`) と補完 (`Tab`)。
  **ドローモードを候補方式に組み直した** — 常に「直前の確定点 → カーソル」の
  候補があり、`P` `R` `E` が種類を変え、`Space` が種類によらず確定する (§4.2)。
- **M8 (ビュー) 完了** — `zi` `zo` のズーム (1押し 1.25 倍、0.1〜32 倍、固定点はカーソル、
  `3zi` のようにカウントで段数)、`zz` でカーソル中心化、`H` `M` `L` と `g0` `gm` `g$` で
  表示領域の端と中央へ。可視範囲はキャンバスの外へ出さず、カーソルが画面から出そうなら
  ビューが追う。倍率は等倍でないときだけステータスラインに出る。
  ジャンプリスト (`<C-o>` `<C-i>`) — hjkl 以外の移動とヒントジャンプを積む。
- **M9 (配布) 完了** — CI (`.github/workflows/`) が push と PR で fmt・clippy・test を
  ubuntu と windows で回し、タグ `v*` を push すると両OSのバイナリが Release に出る。
  v0.1.1 を出し、Linux と Windows の両方で実機の動作を確認した。
  **実機での確認は Linux を基準にする** (§9 の「配布」)。Windows は CI のビルドとテストに任せ、
  手動では確かめない。起動さえすれば Linux と同じに動く作りで、起動を妨げる類の不具合
  (C ランタイム、サーフェス) は CI とバイナリの中身の検査で拾う。
- **M9 のあとの合間 (移動まわり)** — 移動とビュー操作を共通の表 `MOVEMENT` にまとめて
  ノーマル・ビジュアル・ドローに入れた (作図中の `zi` `w` `f` が効く)。割り当ての無いキーは
  `no mapping: zq` と知らせる。`{N}gg` `{N}G` でグリッドの N 行目、`{N}|` で N 列目 (0 始まり)。
  `F` で注目点へのヒントジャンプ (注目点は `Object::snap_points`)。`e` でオブジェクトの末尾へ
  (末尾は `Object::end_point`。代表点 `anchor` の向かい側)。
- **M9 のあとの編集まわり** — `:fill` `:stroke` `:move` `:scale` `:rotate` を `.` で
  繰り返せるようにした。ビジュアルの `.` は選択集合に対して繰り返す。
  重なり順を変えるオペレータ `>` `<` (カウントで段数)。
  反転した矩形に 180° の回転が付かないよう、回転角を (-90°, 90°] に収める。
- **M10 (設定と拡張) 完了** — 起動時に Lua の設定ファイル (`VINK_CONFIG`、無ければ
  `$XDG_CONFIG_HOME/vink/init.lua` か `%APPDATA%\vink\init.lua`) を読む。`vink.map` (右辺は `:` 行か
  関数)・`vink.command`・`vink.ex`・`print` (ステータスラインへ)。ユーザーコマンド1回は undo 1回・
  `.` 1回で、ビジュアルの選択はコマンドが終わってから消費する。`:source [file]`。設定例は `docs/init.lua`
  (テストが読み込むので、書き換えたらテストも通す)。
- **M11 (グループ) 完了** — ドキュメントを木にした (ルート → レイヤー → グループ → オブジェクト、
  レイヤーも `Group`)。グループは剛体変換 (`Rigid`) だけを持つ。SVG の `<g>` の入れ子と `transform`、
  スタイルの継承を読み書きする。一回の作図で2つ以上描いたら `ESC` でまとめる。`ag` (`dag` `yag` `>ag`、
  ビジュアルで重ねると外へ広げる)、`:group` `:ungroup` (既定のキー無し)。グループの `m` `r` は変換を、`s` は
  子の座標を変える。レイヤーは最小限: 今のレイヤー (`Document::active_layer`) へ描き、`o` で上に新しい
  レイヤーを作って描く (最初の確定のときに作る)、`:layer` で一覧と切り替え。移動・表示・ロックは §8。
- **M12 (画像) 完了** — `:image file` で PNG / JPEG を置く。画像は `Shape::Image` で、一般のアフィン変換
  (画素 → 親の座標) と `Arc<ImageData>` (元のバイト列と復号した `Pixmap`) を持つ。矩形と違い半回転や鏡映を畳まない。
  当たり判定は縁だけ。SVG には元のバイト列を base64 の data URI で `<image href>` に埋め込み、読むときは
  `xlink:href` とファイル参照 (SVG からの相対パス) も受ける。JPEG は zune-jpeg、PNG は vello_cpu の `from_png`。
  トレース用の下敷き (`:background` / `:nobackground`) は `Document::background` に1枚だけ、木の外に持つ (モーション・ヒント・
  オペレータから見えない)。キャンバスに収めて中央に敷き、紙の色を半分重ねてグリッドと図形より下に描く。差し替えは
  `CommandKind::Background` で履歴に積む。SVG では `<svg>` 直下の先頭の `<image data-vink="background">`。
- **M13 (テキスト) の1つ目** — `:text 文字列` で文字を置く。文字は `Shape::Text` で、1行の本文・ファミリー名・大きさ・
  一般のアフィン変換を持つ (画像と同じく半回転を畳まない。`s` の伸びは変換に入れ、大きさの値は変えない)。整形は parley
  (`src/text.rs` に閉じ、結果を覚えておく)。本文用に Noto Sans JP を同梱し、OS のフォントは fontique で探して名前で選ぶ
  (`:set font=` `:font`、`Tab` で補完)。代わりのフォントの順は 選んだフォント → 同梱 → OS。テストでは OS のフォントを読まない。
  当たり判定は字の箱の中ならどこでも。SVG は `<text>` で、`font-family` に選んだ名前と同梱の名前を並べる。
  IME はコマンドラインでだけ開く (`Editor::accepts_text` を `app.rs` が見る)。ステータスラインの英字以外は同梱の Noto Sans JP で描く。
- **M13 (テキスト) の2つ目の前半** — `t` でキャンバスの上に打つテキストモード (`Mode::Text`、状態は `editor/typing.rs` の
  `TypingState`)。キーマップを引かず打鍵を字として受ける (コマンドラインと同じ)。`Enter` は同じ文字の中の改行で、SVG では
  行ごとの `<tspan x y>`。文字の上で `t` を押しても新しい文字を始める。IME はテキストモードでも開き、候補窓は打つ位置へ寄せる。
- **M13 (テキスト) の2つ目の後半** — 既にある文字の書き換え。`a` でカーソル直下の文字の末尾から打ち足し、`c` (オペレータ。
  `cc`・ビジュアルの `c`) で空にして打ち直す。どちらも同じテキストモードに入り、`TypingState` が新しい文字か既にある文字か
  (`TypingTarget`) を持つ。打っているあいだは元の文字を描かず (`Editor::typing_target`)、`ESC` で本文だけを `Replace` で差し替える。
  ノーマルの `a` と目的語の `ag` がぶつかるので、オペレータの後ろでだけ引く表 (`OPERATOR_PENDING`) を分けた。
- **M13 の続き (パスの `a` `c`)** — `a` を開いたパスに使うと末尾へ移ってドローモードに入り、末尾から続けてパスで
  描いた区間を同じパスに繋ぐ (`DrawState` の `extend`。描いている途中は元のパスを描かず `Editor::drawing_pieces` が継ぎ足した姿を出す)。
  `c` をパス・矩形・楕円に使うと消して始点から描き直し、描いたものは消した図形のスタイルで同じ居場所へ入る (`DrawState` の `replace`)。
  入口は `typing.rs` の `start_appending` / `change` で、文字なら打つほう、そうでなければ `draw.rs` の `start_extending` / `start_redrawing` へ分かれる。
- **M13 のあとのレイヤー操作** — `:tolayer` (暗黙の対象を別のレイヤーのいちばん上へ。画面の位置を保つ)、`:layermove` `:layername`
  `:layerdelete`、`:layerhide` `:layershow` `:layerlock` `:layerunlock`。どれも既定のキー無し。隠したレイヤーとロックしたレイヤーは
  `Document::leaves` が飛ばすのでモーション・ヒント・選択・オペレータから見えず、描画は `Document::drawn_leaves` (隠したものだけ飛ばす) を辿る。
  名前・表示・ロックの変更は `CommandKind::Layer` で履歴に積む。SVG では `display="none"` と Inkscape の `sodipodi:insensitive`。
  `:set focus` で今のレイヤーに絞る (`Editor::focus`)。対象の取り方 (`target_under_cursor`・通過ルール・矩形選択・選択集合) だけを絞り、
  モーションは絞らない。描画はほかのレイヤーのひと続きを `Frame::push_opacity` で薄める。葉のレイヤーは `Leaf::layer`。
- **M14 (曲線) の1つ目** — ドローモードの `B` (`DrawKind::Curve`) で、続けて打った点をすべて通るなめらかな曲線を描く
  (Catmull-Rom を3次ベジェに直す。`draw.rs` の `append_segments`)。`P` と続ければ1本のパスに繋がる (`DrawKind::is_line`)。
  候補を見せるあいだはカーソルを次の点とみなして直前の区間も曲げる (`DrawState::next_curve_point`)。通過ルールは曲線を弦に分けて測る。
- **M14 (曲線) の2つ目** — ノーマルの `B` で点の編集 (`Mode::Points`、状態は `editor/points.rs` の `PointEditState`) に入る。
  頂点と制御点に `F` と同じラベル (`HintTarget::PathPoint`) を振り、掴んだ点は打鍵のたびにカーソルへ合わせる
  (`Editor::dispatch_key` の出口の `follow_grabbed_point`)。頂点は両側の制御点ごと、制御点は同じ頂点の反対側を向きだけ揃えて動く。
  `c` で反対側を揃えない (角)。編集中の hjkl は格子へ寄せない。形はキャンバス座標で持ち、`ESC` で `Replace` を1回積む。
- **M14 (曲線) の3つ目** — ノーマルの `~` でカーソルにいちばん近い区間の直線と曲線を切り替える (`editor/segment.rs`)。曲げた形は隣の区間から決め、
  隣が曲線ならその向きを引き継ぐ。曲がらなければ進む向きの左へ膨らませる。閉じる線は `ClosePath` の前に `CurveTo` を差し込む。M14 はこれで完了。
- **M14 のあとの合間 (`al` と名前つき選択)** — `al` はカーソル直下の葉が属するレイヤーの葉すべてを指す目的語 (`Target::Layer`)。決め方は
  `editor/selection.rs` の `layer_targets_at_cursor` (`Document::leaves` から引くので、隠した・ロックしたレイヤーは自然に外れる)。`ag` と同じく
  オペレータの後ろ (`OPERATOR_PENDING`) とビジュアルでだけ引く。カウントは付けられず、パーサが打たれた数を操作の `count` へ残して
  エディタがエラーにする (黙って捨てない)。名前つき選択は `"` (ノーマルとビジュアル) からレジスタ名待ち (`PendingInput::Register`) に入る。
  ビジュアルなら枠名の打鍵でその場で覚えて (`store_selection`) ノーマルへ戻り、ノーマルならさらに `v` を待って戻す (`restore_named_selection`。
  `gv` と同じく消えたものと focus の外を落とす)。枠はエディタの中だけ (`named_selections`) で、ドキュメントにも履歴にも乗らない。
  showcmd は `Editor::pending_display` がパーサの未確定入力に枠名待ちを足して出す (render はこちらを引く)。
- **M15 (拡張の窓) 完了** — `vink.popup` (`editor/popup.rs`) はキャンバスに重ねるモーダルの窓で、Lua が返す描画コマンドの列
  (fill / frame / line / text / swatch) を描く。開いたときとキー処理のあとに `render(state)` を呼び直し、`keys` の関数が
  `"close"` を返せば閉じる。Enter / Esc は `on_confirm` / `on_cancel`。色選択の窓は同じ `Popup` の形の組み込みで、
  `:fill` `:stroke` の引数省略、`:set fill=` `:stroke=` の値省略、`vink.pick_color` が同じものを使う。
  `vink.layers` `vink.history` `vink.history_goto` は単純な表を返す/受け取るだけで、UI は `docs/init.lua` の例
  (`:Layers` `:History`、`gl` `gh` に割り当て) に置いた。`al` と名前つき選択 (`"<reg>` `"<reg>v`) も M15 に入る。
- **M14 のあと (下敷きの見え方)** — `:set backgroundvisible` / `nobackgroundvisible` / `backgroundvisible!` で下敷きを隠し、
  `:set backgroundopacity=N` (0〜1、既定 0.5) で濃さを変える。どちらも見え方の設定 (`Editor` のフィールド) で、履歴にも SVG にも入らない。
  隠しても下敷きそのものは消さない (`:nobackground` とは別)。
  実装は M15 まで追いついており、§1〜§6 の本文にマイルストーン番号を添えてある。

### モジュール構成

| パス | 役割 |
|---|---|
| `src/mode.rs` | モード定義 (§4) |
| `src/input/key.rs` | キーの内部表現と vim風記法 (`gg`, `<C-v>`, `<Esc>`) の相互変換 |
| `src/input/command.rs` | モーション・オペレータ・単発の動作の語彙 (§4.1) と、それをまとめた公開の操作 `Action` (§5) |
| `src/input/keymap.rs` | モード別キーマップ表 (§5) |
| `src/input/parser.rs` | `[count][operator][count][motion]` のステートマシン (§5) |
| `src/input/from_winit.rs` | winit のキーイベントを内部表現に落とす境界 |
| `src/document.rs` | ドキュメントモデル。木 (`Group` と `Object`)、居場所、z順 (前順に辿って導く)、図形の幾何 (§3.1)。`Leaf` がキャンバス座標で読む窓口 |
| `src/history.rs` | 編集コマンドと undoツリー (§3.1)。未保存の判定もここ (保存した時点のノードとの比較) |
| `src/text.rs` | 本文の整形 (M13)。parley でフォントを選んで字を並べ、結果を覚えておく。同梱フォントと OS のフォントの一覧 |
| `src/image.rs` | 画像のデータ (§3.1、M12)。PNG / JPEG を読み、元のバイト列と描画用の `Pixmap` を持つ。data URI との変換 |
| `src/hint.rs` | ヒントジャンプのラベル生成と状態 (§4.1 の `f` / `F`) |
| `src/svg.rs` | SVG の書き出しと読み込み (§4.4 の `:w` と `:e`)。どちらも自前 |
| `src/cmdline.rs` | コマンドラインの入力状態 — 履歴と補完 (§4.4) |
| `src/view.rs` | ズームとパン。キャンバス座標と画面座標の対応 (§4.1 の `zz` `zi` `zo`) |
| `src/editor/mod.rs` | エディタ状態と `Editor::run(Action)`。モードとその状態 (作図中の点列・選択集合・変形の量・コマンドラインの戻り先) は `ModeState` 1つにまとめてある。カーソル移動とビューもここ |
| `src/editor/selection.rs` | 対象の決め方 (§3.2)。カーソル直下・通過ルール・ビジュアルの選択集合と `TargetPolicy` |
| `src/editor/edit.rs` | オペレータ・ペースト・`.`・マクロ・undo とレジスタ (§4.1) |
| `src/editor/transform.rs` | 変形 (§4.1 の `m` `s` `r` `S` `R`)。プレビューの重ね描きと確定 |
| `src/editor/draw.rs` | ドローモード (§4.2) の作図状態と確定。パスへの描き足し (`a`) と図形の描き直し (`c`) もここ |
| `src/editor/points.rs` | 点の編集 (§4.7、M14)。パスの頂点と制御点を掴んで動かす状態と確定 |
| `src/editor/segment.rs` | `~` (§4.1、M14)。区間の直線と曲線の切り替え |
| `src/editor/typing.rs` | テキストモード (§4.6、M13) の打っている途中の文字と確定、既にある文字の書き換え (`a` `c`)、文字のペン |
| `src/editor/popup.rs` | ポップアップと色選択 (§4.5、§6、M15)。Lua の描画コマンドの列、組み込みの色選択の窓、`vink.popup` `vink.pick_color` の本体 |
| `src/editor/ex.rs` | `:` コマンドの登録表 `EX_COMMANDS` と `:set` の設定の登録表、その処理 (§4.4) |
| `src/editor/script.rs` | 設定ファイルと拡張 (§4.5)。Lua の状態 `Script`、`vink.*` の本体、ユーザー定義コマンドの実行、`:source` |
| `src/editor/tests.rs` | エディタのテスト。打鍵を流して振る舞いを確かめる |
| `src/render/` | 画面の描画 (§6)。`frame.rs` が vello_cpu の描画先、`text.rs` はステータスラインの文字 (英字は DejaVu、ほかは同梱の Noto Sans JP)、`snapshot.rs` は描画のスナップショットテスト |
| `src/app.rs` | winit イベントループと、描いたピクセルを softbuffer でウィンドウへ出す結線 |
| `src/ime.rs` | コマンドラインを抜けるときに IME の日本語入力をオフにする (M13)。fcitx5 (`fcitx5-remote -c`) と Windows (IMM) |
| `src/panic_log.rs` | 落ちたときの内容を `vink-panic.log` に残す (§9 の配布) |

拡張の勘所:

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
- **`:` コマンドを増やす** → `editor/ex.rs` の `EX_COMMANDS` に名前・引数の種類 (`ArgKind`)・
  処理を1行足す。実行も補完もこの表を引くので、ほかに書き足す所は無い。暗黙の対象を変える
  編集なら `repeatable: true` にすると、成功したときに行ごと `.` の対象として覚える。`:set` の設定は
  値を取るものが `VALUE_SETTINGS`、真偽のものが `Display::ALL` (`zr` `zg` と同じ処理を通る)。
- **オブジェクトの指し方を増やす** → `Editor::motion_path` に経路を足せば、`w`/`b` と
  同じように通過ルールが効く。選択もオペレータの目的語も同じ経路から決まる。
- **ドキュメントを変える操作を足す** → 既存のオブジェクトの中身 (形・スタイル) を変えるだけなら、
  変える前と後の節 (`Node`。グループなら子ごと) を `CommandKind::Replace { before, after }` に入れて
  `History::push` を呼ぶ。undo は前のスナップショットを書き戻すだけなので、逆操作は書かなくてよい。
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
- **ヒントで指すものを増やす** → `hint.rs` の `HintTarget` に variant を足し、
  `Editor::take_hint` に着地の仕方を書く。ラベルの振り方と入力は `HintState::labeled` が共通で持つ。
  図形の注目点 (`F` の候補) を変えるなら `Object::snap_points`。
- **文法の語を増やす** → `command.rs` に variant を足す。オペレータとモーションは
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
- テスト: `nix develop -c cargo test`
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

書き出した SVG を確かめるほうが確実な場面も多い。`:w /tmp/x.svg` して中身を読む。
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
