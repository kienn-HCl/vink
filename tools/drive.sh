#!/usr/bin/env bash
# 動いている vink にキーを送り、そのウィンドウを画像として取り出す。
#
# GUI は自動テストで押さえられないので、実機で触ったときの見た目を確認するための道具。
#
# 使い方:
#   nix develop -c cargo build
#   nix develop -c ./target/debug/vink &     # 起動しておく
#   nix develop -c tools/drive.sh out i 3l 2j @space @Escape
#
# 第1引数が出力名、以降が送るキー。`@名前` は特殊キー (wtype -k に渡す名前)。
#   @Return @Escape @space @Tab @BackSpace @Up @Down
# `^文字` は Ctrl 修飾 (`^o` で Ctrl-O)。
# それ以外の引数は文字列としてそのまま打たれる。
#
# 出力: $VINK_SHOT_DIR/<名前>.png       ウィンドウ全体
#       $VINK_SHOT_DIR/<名前>_trim.png  キャンバスとステータスラインだけ (pillow があれば)
#
# 前提: Wayland で niri が動いていること。ウィンドウの選択と画面の取得に
#       `niri msg` を使う。他のコンポジタなら、そこだけ読み替える。
set -euo pipefail

SHOT_DIR="${VINK_SHOT_DIR:-${TMPDIR:-/tmp}/vink-shots}"
mkdir -p "$SHOT_DIR"

if [ $# -lt 1 ]; then
  echo "usage: $0 <出力名> [キー...]" >&2
  exit 2
fi
name=$1
shift

window=$(niri msg --json windows | python3 -c '
import json, sys
ids = [w["id"] for w in json.load(sys.stdin) if w.get("title") == "vink"]
if not ids:
    sys.exit("vink のウィンドウが見つからない。先に起動しておくこと")
print(ids[0])
')
niri msg action focus-window --id "$window" > /dev/null
sleep 0.6

for arg in "$@"; do
  case "$arg" in
    @*) wtype -k "${arg#@}" ;;
    ^?) wtype -M ctrl -k "${arg#^}" -m ctrl ;;
    *)  wtype -- "$arg" ;;
  esac
  sleep 0.35
done

# 撮る直前にフォーカスを確かめる。別のウィンドウを撮ると意味がない。
focused=$(niri msg --json focused-window | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
if [ "$focused" != "$window" ]; then
  echo "フォーカスが vink にない (id=$focused)" >&2
  exit 1
fi

niri msg action screenshot-window > /dev/null
sleep 0.6
wl-paste > "$SHOT_DIR/$name.png"
echo "$SHOT_DIR/$name.png"

# キャンバスとステータスラインだけを切り出す。ウィンドウ全体は縦に長く、
# 見たいところが小さくなるため。
python3 - "$SHOT_DIR/$name.png" "$SHOT_DIR/${name}_trim.png" <<'PY' || true
import sys

try:
    from PIL import Image
except ImportError:
    sys.exit(0)

src, dst = sys.argv[1], sys.argv[2]
im = Image.open(src).convert("RGB")
w, h = im.size
px = im.load()

# キャンバス (白い紙) の外接矩形を粗く探す。
xs, ys = [], []
for y in range(0, h, 4):
    for x in range(0, w, 4):
        r, g, b = px[x, y]
        if r > 240 and g > 240 and b > 240:
            xs.append(x)
            ys.append(y)
pad = 30
box = (
    (max(0, min(xs) - pad), max(0, min(ys) - pad), min(w, max(xs) + pad), min(h, max(ys) + pad))
    if xs
    else (0, 0, w, h // 2)
)
canvas = im.crop(box)
# 拡大して紙が画面を覆っていると、切り出しが既に最下部まで届いている。
# そこへステータス帯を貼ると同じ場所が二度写るので、そのまま出す。
if box[3] >= h - 8:
    canvas.save(dst)
else:
    # 補完のポップアップも入るよう、下から少し広めに取る。
    status = im.crop((0, max(0, h - 340), w, h))
    out = Image.new(
        "RGB",
        (max(canvas.width, status.width), canvas.height + status.height + 6),
        (0, 0, 0),
    )
    out.paste(canvas, (0, 0))
    out.paste(status, (0, canvas.height + 6))
    out.save(dst)
print(dst)
PY
