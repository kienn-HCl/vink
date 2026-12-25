# vink 開発の記録

技術選定の経緯と、マイルストーンごとの実装の記録。今の決まりは [CLAUDE.md](../CLAUDE.md) と
[vink-spec.md](../vink-spec.md) が正で、ここは「なぜこうなったか」「いつ何を入れたか」を調べるときに読む。
文中の「§」は vink-spec.md の節を指す。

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
- **M15 のあと (保存の安全・SVG の読み込み・カウント・マウス)**
  - 閉じる操作は `Editor::request_close` が決める。未保存の変更か確定していない作図など (`Editor::has_uncommitted`) があれば1回目を止め、
    打鍵か文字入力で数え直す (`close_armed`)。`:w` は別の既存ファイルを拒否し、`:w!` `:wq!` `:x!` で上書きする (`is_other_existing_file`)。
  - `svg.rs` の `canvas_and_transform` が `width` `height` と `viewBox` からキャンバスと写す変換を求め、`Rigid::split` の残りとして葉へ焼き込む。
    長さは `parse_px` が単位を直す。`<g>` の外の図形は続くものどうしで1枚のレイヤーになる。飛ばした要素の数は `ReadSvg::skipped` で `:e` へ渡る。
  - 使わないカウントはパーサがエラーにする (`Outcome::CountNotAllowed`)。使うかどうかは語彙の `uses_count` が決める。
  - マウスは `pointer.rs` がイベントをパンの量かズームの段数に直し、`Editor` のビューだけを動かす。キー列の途中とヒントのラベル待ちでは
    `follow_cursor` を呼ばないので、動かした先を見ながら `f` で飛べる。
- **M15 のあと (`df<ラベル>`・保存の置き換え・許容半径の下限)**
  - オペレータの後ろの `f` は `Target::Hint`。`Editor::start_operator_hint` が対象に取れる葉にだけラベルを出し、待っているオペレータは
    `PendingInput::Hint` が持つ。選ばれたら `apply_operator_to` (対象が決まったあとの共通の処理) へ渡し、`.` には `Target::Implicit` で覚える。
  - `svg::write_file` は `safe_write.rs` を通り、同じフォルダの一時ファイルに書いてから `rename` する。置き換えると困るものは直接書く。
  - `Editor::hit_radius` はグリッド幅と、画面上の 4px (`HIT_MIN_SCREEN`) の大きいほう。
