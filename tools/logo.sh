#!/usr/bin/env bash
# vink のロゴ (docs/logo.svg) を vink で描き、その様子を動画 (docs/logo.gif) に撮る。
#
#   nix develop -c cargo build
#   nix develop -c tools/logo.sh
#
# ロゴは万年筆のペン先を「v」に見立て、その先端にベースラインを揃えて小さく「ink」と書いたもの。
# vi (ペン先と i) を朱色、nk を紺にする。全部を紺で描いてから、ビジュアルで vi を選んで塗り替える。
# 単位は gridwidth=4 のマス (4px)。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export VINK_SHOT_DIR="${VINK_SHOT_DIR:-/tmp/vink-shots}"
export VINK_VIDEO_TAIL="${VINK_VIDEO_TAIL:-3}"
# GIF の幅に合わせて小さく撮る。
export VINK_HEADLESS_SIZE="${VINK_HEADLESS_SIZE:-720x540}"

# `:w! docs/logo.svg` を相対パスで打つので、vink をリポジトリの直下で起こす。
# 絶対パスにするとホームディレクトリが動画に写る。
cd "$ROOT"
mkdir -p docs
tools/headless.sh restart > /dev/null

keys=(
  # 横長のキャンバスにし、拡大して、細かいグリッドにする。
  ":resize 280x176" @Return 3zi ":set gridwidth=4" @Return
  # ペン (次に描くものの色と太さ) を紺にする。全部を紺で描いてから、vi を塗り替える。
  ":set fill=#284b75" @Return ":set stroke=#284b75" @Return ":set strokewidth=2" @Return
  # ペン先 (v)。{N}gg で N 行目、{N}| で N 列目へ飛んでから描く。
  4gg10\| i 18l @space 6l15j @space 15h21j @space 15h21k @space 6l15k @space @Escape
  # 切れ込み。F でペン先の注目点にラベルを出し、先端 (f) へ飛んで、そこから上へ引く。
  ":set fill=none" @Return ":set stroke=#ffffff" @Return ":set strokewidth=3" @Return
  F f i 18k @space @Escape
  # 穴。
  ":set fill=#ffffff" @Return
  19gg16\| i E 6l6j @space @Escape
  # i の縦棒と点。
  ":set fill=none" @Return ":set stroke=#284b75" @Return ":set strokewidth=6" @Return
  28gg36\| i 12j @space @Escape
  ":set fill=#284b75" @Return ":set strokewidth=2" @Return
  23gg35\| i E 2l2j @space @Escape
  # n と k を一回の作図で。次の始点へ動いてから Enter で区切る。ESC で1つのグループにまとまる。
  ":set fill=none" @Return ":set strokewidth=6" @Return
  40gg42\| i 12k @space 6l @space 3l3j @space 9j @space
  6l18k @Return 18j @space
  9l12k @Return 9h6j @space 9l6j @space @Escape
  # vi を塗り替える。v で選び始め、f のヒントでペン先 (a) と i の点 (g) を足して塗る。
  # gv で選び直し、i の縦棒 (f) も足して線の色を変える (線の太さはそのまま)。
  gg0 v f a f g ":fill #e76f51" @Return
  gv f f ":stroke #e76f51" @Return
  # 書き出して、カーソルを右上の空いたところへ逃がし、グリッドを消して仕上がりを見せる。
  ":w! docs/logo.svg" @Return gg\$ zg
)
tools/drive.sh --video logo "${keys[@]}"

tools/headless.sh stop > /dev/null

# 2 倍速にする。打鍵の字幕は焼き込み済みなので、速めても画面とずれない。
ffmpeg -y -loglevel error -i "$VINK_SHOT_DIR/logo.mkv" \
  -vf "setpts=PTS/2,fps=12,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=none" \
  docs/logo.gif
echo "$ROOT/docs/logo.svg"
echo "$ROOT/docs/logo.gif"
