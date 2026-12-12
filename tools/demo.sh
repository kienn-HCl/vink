#!/usr/bin/env bash
# README のデモ動画 (docs/demo.gif) を撮り直す。
#
#   nix develop -c cargo build
#   nix develop -c tools/demo.sh
#
# ヘッドレスの sway で vink をまっさらに起動し直し、tools/drive.sh で打鍵を録って GIF にする。
# 操作を変えたら、ここのキー列を直して撮り直す。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export VINK_SHOT_DIR="${VINK_SHOT_DIR:-/tmp/vink-shots}"
export VINK_KEY_DELAY="${VINK_KEY_DELAY:-450}"

"$ROOT/tools/headless.sh" restart > /dev/null

# 家を描き (矩形 + 屋根のパス)、矩形選択でヤンクして2回貼り (2回目は `.`)、
# undo / redo し、1軒を対象中心で回して、SVG に書き出す。
"$ROOT/tools/drive.sh" --video demo \
  20h8k i R 10l8j @space P 10h8k @Return 5l5k @space 5l5j @space @Escape \
  2l9j ^v 14h15k y 16l p 16l . u ^r \
  ^v 13l15j R 15l @Escape \
  ":w /tmp/houses.svg" @Return

"$ROOT/tools/headless.sh" stop > /dev/null

mkdir -p "$ROOT/docs"
# パレットを動画から作ってから GIF にする。既定のパレットだとグリッドの薄い灰色が潰れる。
ffmpeg -y -loglevel error -i "$VINK_SHOT_DIR/demo.mp4" \
  -vf "fps=12,scale=720:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=none" \
  "$ROOT/docs/demo.gif"
echo "$ROOT/docs/demo.gif"
