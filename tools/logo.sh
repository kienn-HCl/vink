#!/usr/bin/env bash
# vink のロゴ (docs/logo.svg) を vink で描き、その様子を動画 (docs/logo.gif) に撮る。
#
#   nix develop -c cargo build
#   nix develop -c tools/logo.sh
#
# ロゴは万年筆のペン先を「v」に見立て、その先端にベースラインを揃えて小さく「ink」と書いたもの。
# vi (ペン先と i) を朱色、nk を紺にする。全部を紺で描いてから、vi を塗り替える。
# 単位は gridwidth=4 のマス (4px)。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export VINK_SHOT_DIR="${VINK_SHOT_DIR:-/tmp/vink-shots}"
export VINK_VIDEO_TAIL="${VINK_VIDEO_TAIL:-3}"
# GIF の幅に合わせて小さく撮る。lavapipe の描画は画素数に比例して重く、
# 大きく撮ると打鍵に描画が追いつかない。
export VINK_HEADLESS_SIZE="${VINK_HEADLESS_SIZE:-720x540}"

# `:w docs/logo.svg` を相対パスで打つので、vink をリポジトリの直下で起こす。
# 絶対パスにするとホームディレクトリが動画に写る。
cd "$ROOT"
mkdir -p docs
tools/headless.sh restart > /dev/null

keys=(
  # 横長のキャンバスにし、拡大して、細かいグリッドにする。原点から測り始める。
  ":resize 280x176" @Return 3zi ":set gridwidth=4" @Return gg0
  # まず全部を紺で描き、形ができてから vi (ペン先と i) を朱色に塗り替える。
  #
  # これから描くものの色と太さ (ペン) は :set fill= / stroke= / strokewidth= で変える。
  # :fill / :stroke は既にあるオブジェクト用で、塗り替えは最後にまとめて行う。
  # ペン先 (v)。上辺 → 右肩 → 先端 → 左肩 → 上辺へ戻る。
  10l4j ":set fill=#284b75" @Return ":set stroke=#284b75" @Return ":set strokewidth=2" @Return
  i 18l @space 6l15j @space 15h21j @space 15h21k @space 6l15k @space @Escape
  # 切れ込み。穴の中心から先端へ。
  9l18j ":set fill=none" @Return ":set stroke=#ffffff" @Return ":set strokewidth=3" @Return
  i 18j @space @Escape
  # 穴。
  3h21k ":set fill=#ffffff" @Return
  i E 6l6j @space @Escape
  # i。ベースラインはペン先の先端に揃える。
  14l3j ":set fill=none" @Return ":set stroke=#284b75" @Return ":set strokewidth=6" @Return
  i 12j @space @Escape
  1h17k ":set fill=#284b75" @Return ":set stroke=#284b75" @Return ":set strokewidth=2" @Return
  i E 2l2j @space @Escape
  # n k。
  5l15j ":set fill=none" @Return ":set stroke=#284b75" @Return ":set strokewidth=6" @Return
  i 12k @space 6l @space 3l3j @space 9j @space @Escape
  6l18k i 18j @space @Escape
  9l12k i 9h6j @space 9l6j @space @Escape
  # 塗り替え。w / b は描いた順にオブジェクトを辿る (ペン先, 切れ込み, 穴, i, 点, n, k, k の腕)。
  # k の腕から 7 つ戻ってペン先へ、3 つ進んで i へ、1 つ進んで点へ。
  # :stroke に太さを書かなければ、元の太さのまま色だけ変わる。
  7b ":fill #e76f51" @Return ":stroke #e76f51" @Return
  3w ":stroke #e76f51" @Return
  w ":fill #e76f51" @Return ":stroke #e76f51" @Return
  # 書き出して、カーソルを右上の空いたところへ逃がし、グリッドを消して仕上がりを見せる。
  ":w docs/logo.svg" @Return gg$ zg
)
tools/drive.sh --video logo "${keys[@]}"

tools/headless.sh stop > /dev/null

# 2 倍速にする。打鍵の字幕は焼き込み済みなので、速めても画面とずれない。
ffmpeg -y -loglevel error -i "$VINK_SHOT_DIR/logo.mkv" \
  -vf "setpts=PTS/2,fps=12,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=none" \
  docs/logo.gif
echo "$ROOT/docs/logo.svg"
echo "$ROOT/docs/logo.gif"
