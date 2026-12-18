#!/usr/bin/env bash
# 動いている vink にキーを送り、そのウィンドウを画像 (と、望めば動画) として取り出す。
#
# GUI は自動テストで押さえられないので、実機で触ったときの見た目を確認するための道具。
#
# 使い方:
#   nix develop -c cargo build
#   nix develop -c ./target/debug/vink &     # 起動しておく (画面が無いなら tools/headless.sh start)
#   nix develop -c tools/drive.sh out i 3l 2j @space @Escape
#   nix develop -c tools/drive.sh --video out i 3l 2j @space @Escape   # 打鍵の様子を録る
#
# 第1引数が出力名、以降が送るキー。`@名前` は特殊キー (wtype -k に渡す名前)。
#   @Return @Escape @space @Tab @BackSpace @Up @Down
# `^文字` は Ctrl 修飾 (`^o` で Ctrl-O)。
# それ以外の引数は文字列としてそのまま打たれる。
#
# 出力: $VINK_SHOT_DIR/<名前>.png       ウィンドウ全体 (最後の打鍵のあと)
#       $VINK_SHOT_DIR/<名前>_trim.png  キャンバスとステータスラインだけ (pillow があれば)
#       $VINK_SHOT_DIR/<名前>.mp4       --video のとき。最初の打鍵の前から最後の打鍵のあとまで。
#                                       打ったキーを右下に字幕で焼き込む (tools/keys_ass.py)
#       $VINK_SHOT_DIR/<名前>.mkv       同じ内容の可逆版。GIF などへ変換するときの元
#
# 相手にするコンポジタ:
#   - tools/headless.sh で立てたヘッドレスの sway (動いていればこちらを優先)
#   - それ以外は、デスクトップで動いている niri (`niri msg` でウィンドウを選んで撮る)
set -euo pipefail

# 既定は /tmp 直下。$TMPDIR は nix develop が一時ディレクトリに差し替え、抜けると消える。
SHOT_DIR="${VINK_SHOT_DIR:-/tmp/vink-shots}"
mkdir -p "$SHOT_DIR"

video=false
if [ "${1:-}" = "--video" ]; then
  video=true
  shift
fi
if [ $# -lt 1 ]; then
  echo "usage: $0 [--video] <出力名> [キー...]" >&2
  exit 2
fi
name=$1
shift

HEADLESS_ENV="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/vink-headless/env"
if [ -f "$HEADLESS_ENV" ]; then
  # shellcheck disable=SC1090
  . "$HEADLESS_ENV"
  backend=sway
else
  backend=niri
fi

# --- コンポジタごとの差分はここに閉じる -----------------------------------

# vink のウィンドウを前に出し、識別子を出力する。
focus_vink() {
  case $backend in
    sway)
      swaymsg '[title="^vink$"] focus' > /dev/null \
        || { echo "vink のウィンドウが見つからない。tools/headless.sh start を先に" >&2; exit 1; }
      echo vink
      ;;
    niri)
      local id
      id=$(niri msg --json windows | python3 -c '
import json, sys
ids = [w["id"] for w in json.load(sys.stdin) if w.get("title") == "vink"]
if not ids:
    sys.exit("vink のウィンドウが見つからない。先に起動しておくこと")
print(ids[0])
')
      niri msg action focus-window --id "$id" > /dev/null
      echo "$id"
      ;;
  esac
}

# いまフォーカスのあるウィンドウの識別子。
focused_window() {
  case $backend in
    sway)
      swaymsg -t get_tree | python3 -c '
import json, sys
def walk(n):
    if n.get("focused"):
        return n.get("name")
    for c in n.get("nodes", []) + n.get("floating_nodes", []):
        r = walk(c)
        if r is not None:
            return r
print(walk(json.load(sys.stdin)))
'
      ;;
    niri)
      niri msg --json focused-window | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])'
      ;;
  esac
}

# vink のウィンドウを PNG として $1 に書く。
screenshot() {
  case $backend in
    sway)
      local geom
      geom=$(swaymsg -t get_tree | python3 -c '
import json, sys
def walk(n):
    if n.get("name") == "vink" and n.get("pid"):
        r = n["rect"]
        return "%d,%d %dx%d" % (r["x"], r["y"], r["width"], r["height"])
    for c in n.get("nodes", []) + n.get("floating_nodes", []):
        r = walk(c)
        if r:
            return r
print(walk(json.load(sys.stdin)))
')
      grim -g "$geom" "$1"
      ;;
    niri)
      niri msg action screenshot-window > /dev/null
      sleep 0.6
      wl-paste > "$1"
      ;;
  esac
}

# vink が溜まった打鍵を処理し終え、画面が落ち着くまで待つ。
# wtype が戻っても、描画が打鍵に追いついているとは限らない。
wait_idle() {
  case $backend in
    sway)
      local prev="" same=0 cur out
      out=$(output_name)
      for _ in $(seq 200); do
        cur=$(grim -o "$out" - | md5sum)
        if [ "$cur" = "$prev" ]; then
          same=$((same + 1))
          [ $same -ge 2 ] && return
        else
          same=0
        fi
        prev=$cur
        sleep 0.15
      done
      echo "画面が落ち着かないまま進む" >&2
      ;;
    niri) sleep 0.5 ;;
  esac
}

# 録画する出力の名前。
output_name() {
  case $backend in
    sway) swaymsg -t get_outputs | python3 -c 'import json,sys; print([o for o in json.load(sys.stdin) if o["focused"]][0]["name"])' ;;
    niri) niri msg --json focused-output | python3 -c 'import json,sys; print(json.load(sys.stdin)["name"])' ;;
  esac
}

# ---------------------------------------------------------------------------

window=$(focus_vink)
sleep 0.6

recorder=""
if $video; then
  # 可逆 (crf=0) で録る。非可逆だと、画面が大きく変わったあと (グリッドを消すなど) に
  # 前の絵の残像が薄く残り、GIF にまで引き継がれた。
  # 画面に変化があったときだけフレームが出る (ヘッドレスでは特に)。動かない区間も
  # 動画として残るよう、ffmpeg で一定のフレームレートに均してから書き出す。
  raw="$SHOT_DIR/.$name.raw.mkv"
  rm -f "$raw"
  wf-recorder -y -o "$(output_name)" -c libx264rgb -p crf=0 -p preset=ultrafast -f "$raw" > "$SHOT_DIR/.$name.wf.log" 2>&1 &
  recorder=$!
  rec_start=$(date +%s.%N)
  sleep 1.0
fi

# 1引数ずつ打ち、vink が描き終えて画面が落ち着くのを待ってから次へ進む。
# vink は1打鍵ごとに描き直す。時間を決め打ちで流し込むと、描画が遅い環境では未処理の
# 打鍵が溜まり、字幕が画面より何秒も先に進んでしまった (GPU 版を lavapipe で動かしていた頃、
# 1コマ 100ms 以上かかっていた)。
#
# 各引数を打ち始めた時刻を記録し、字幕はその時刻に出す (tools/keys_ass.py)。
#
# wtype は起動のたびに仮想キーボードを作り直し、sway ではそのつど最初の1打鍵が落ちる
# (i や 6l の 6 が消えた)。毎回先頭で Shift を空打ちし、落ちる1打鍵をそれに引き受けさせる。
# IME (Mozc) を試すときは Shift の空打ちで英数に切り替わるので、VINK_PRELUDE_KEY=Hyper_L のように
# IME が無視するキーに替える。
# 文字列は1文字ずつ $VINK_CHAR_DELAY ミリ秒 (既定 60)、引数のあいだは描き終えてから
# さらに $VINK_KEY_DELAY ミリ秒 (既定 300) 空ける。
delay="${VINK_KEY_DELAY:-300}"
char_delay="${VINK_CHAR_DELAY:-60}"
times="$SHOT_DIR/.$name.times"
: > "$times"
for arg in "$@"; do
  keys=(-d "$char_delay" -k "${VINK_PRELUDE_KEY:-Shift_L}" -s 50)
  case "$arg" in
    @*) keys+=(-k "${arg#@}") ;;
    ^?) keys+=(-M ctrl -k "${arg#^}" -m ctrl) ;;
    -*) # 位置引数が - で始まるとオプションと取られるので、先頭の - だけ名前で打つ。
        keys+=(-k minus)
        [ ${#arg} -gt 1 ] && keys+=("${arg#-}") ;;
    *)  keys+=("$arg") ;;
  esac
  date +%s.%N >> "$times"
  wtype "${keys[@]}"
  wait_idle
  sleep "$(awk "BEGIN { print $delay / 1000 }")"
done

if [ -n "$recorder" ]; then
  # 最後のコマを確実に拾ってから止める。
  sleep 0.5
  kill -INT "$recorder"
  # 書き出しを終えても、次のフレームが来るまでプロセスが残る。ヘッドレスでは画面が
  # 変わらない限りフレームが来ないので、少し待って残っていれば落とす。
  for _ in $(seq 30); do
    kill -0 "$recorder" 2>/dev/null || break
    sleep 0.1
  done
  kill -KILL "$recorder" 2>/dev/null || true
  wait "$recorder" 2>/dev/null || true
  # 画面が変わったときにしかフレームが来ないので、録画は最後の変化の時刻で終わる。
  # 最後の状態を見せる時間 ($VINK_VIDEO_TAIL 秒、既定 1) は、最後のコマを複製して足す。
  # 打鍵を字幕として焼き込む。送った時刻は wtype の -s から計算で出せるので、
  # vink には何も足さずに済む。
  subs="$SHOT_DIR/.$name.ass"
  python3 "$(dirname "$0")/keys_ass.py" "$raw" "$subs" "$rec_start" "$times" -- "$@"
  fonts="$(cd "$(dirname "$0")/../assets" && pwd)"
  # 字幕まで焼いた可逆の .mkv を作り、見る用の .mp4 はそこから作る。GIF などへ
  # 変換し直すときは .mkv を元にする (非可逆を二度通すと残像が残る)。
  ffmpeg -y -loglevel error -i "$raw" \
    -vf "fps=30,tpad=stop_mode=clone:stop_duration=${VINK_VIDEO_TAIL:-1.0},ass=$subs:fontsdir=$fonts" \
    -c:v libx264rgb -crf 0 -preset ultrafast "$SHOT_DIR/$name.mkv"
  ffmpeg -y -loglevel error -i "$SHOT_DIR/$name.mkv" -vf format=yuv420p \
    -c:v libx264 -crf 14 -movflags +faststart "$SHOT_DIR/$name.mp4"
  rm -f "$raw" "$subs" "$SHOT_DIR/.$name.wf.log"
  echo "$SHOT_DIR/$name.mp4"
fi

rm -f "$times"

# 撮る直前にフォーカスを確かめる。別のウィンドウを撮ると意味がない。
focused=$(focused_window)
if [ "$focused" != "$window" ]; then
  echo "フォーカスが vink にない ($focused)" >&2
  exit 1
fi

screenshot "$SHOT_DIR/$name.png"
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
    # ウィンドウの背が低いとキャンバスと重なるので、切り出しの下端より上は取らない。
    status = im.crop((0, max(0, h - 340, box[3]), w, h))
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
