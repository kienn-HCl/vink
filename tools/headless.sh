#!/usr/bin/env bash
# 画面の無いマシンで vink を動かす。ヘッドレスの sway を立て、そこに vink を出す。
#
# 使い方 (どれも nix develop の中で):
#   tools/headless.sh start     # sway と vink を起動する (vink は先に cargo build しておく)
#   tools/drive.sh out i 6l @space @Escape     # あとは drive.sh で操作して撮る
#   tools/headless.sh stop      # 両方止める
#
# GPU は lavapipe (CPU で動く Vulkan) で代える。flake が VINK_LAVAPIPE_ICD に
# ICD の場所を入れてくれる。全体には効かせず、このスクリプトで起こす vink だけに渡す。
#
# 状態は $XDG_RUNTIME_DIR/vink-headless/ に置く。env に WAYLAND_DISPLAY と SWAYSOCK が
# 書いてあり、drive.sh はこれがあればヘッドレスの sway を相手にする。
set -euo pipefail

STATE="${XDG_RUNTIME_DIR:?XDG_RUNTIME_DIR が無い}/vink-headless"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# 出力の大きさ。vink の初期ウィンドウ (900x700) が収まり、タイルで全面に広がってもよい大きさ。
SIZE="${VINK_HEADLESS_SIZE:-960x720}"

start() {
  if [ -f "$STATE/env" ]; then
    echo "もう動いている。止めるなら $0 stop" >&2
    exit 1
  fi
  : "${VINK_LAVAPIPE_ICD:?nix develop の中で動かすこと (VINK_LAVAPIPE_ICD が無い)}"
  local bin="${VINK_BIN:-$ROOT/target/debug/vink}"
  [ -x "$bin" ] || { echo "$bin が無い。先に cargo build" >&2; exit 1; }

  mkdir -p "$STATE"
  cat > "$STATE/sway.conf" <<EOF
output HEADLESS-1 resolution $SIZE
output HEADLESS-1 bg #202020 solid_color
default_border none
EOF

  # 既にある wayland-N を避けて、新しくできたソケットを拾う。
  local before after
  before=$(ls "$XDG_RUNTIME_DIR" | grep -E '^wayland-[0-9]+$' || true)
  WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
    setsid sway -c "$STATE/sway.conf" > "$STATE/sway.log" 2>&1 < /dev/null &
  echo $! > "$STATE/sway.pid"

  local display="" sock=""
  for _ in $(seq 50); do
    after=$(ls "$XDG_RUNTIME_DIR" | grep -E '^wayland-[0-9]+$' || true)
    display=$(comm -13 <(echo "$before" | sort) <(echo "$after" | sort) | head -1)
    sock=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.*."$(cat "$STATE/sway.pid")".sock 2>/dev/null | head -1 || true)
    [ -n "$display" ] && [ -n "$sock" ] && break
    sleep 0.1
  done
  if [ -z "$display" ] || [ -z "$sock" ]; then
    echo "sway が立ち上がらない。$STATE/sway.log を見ること" >&2
    tail -5 "$STATE/sway.log" >&2
    stop_quiet
    exit 1
  fi
  printf 'export WAYLAND_DISPLAY=%s\nexport SWAYSOCK=%s\n' "$display" "$sock" > "$STATE/env"

  WAYLAND_DISPLAY="$display" VK_DRIVER_FILES="$VINK_LAVAPIPE_ICD" \
    setsid "$bin" > "$STATE/vink.log" 2>&1 < /dev/null &
  echo $! > "$STATE/vink.pid"

  # ウィンドウが出るまで待つ。lavapipe の初期化 (シェーダのコンパイル) に数秒かかる。
  for _ in $(seq 100); do
    if SWAYSOCK="$sock" swaymsg -t get_tree 2>/dev/null | grep -q '"name": "vink"'; then
      echo "vink が起動した ($display)。ログは $STATE/vink.log"
      return
    fi
    if ! kill -0 "$(cat "$STATE/vink.pid")" 2>/dev/null; then
      echo "vink が落ちた。$STATE/vink.log:" >&2
      tail -5 "$STATE/vink.log" >&2
      stop_quiet
      exit 1
    fi
    sleep 0.2
  done
  echo "vink のウィンドウが出てこない。$STATE/vink.log を見ること" >&2
  exit 1
}

stop_quiet() {
  for p in vink sway; do
    if [ -f "$STATE/$p.pid" ]; then
      kill "$(cat "$STATE/$p.pid")" 2>/dev/null || true
    fi
  done
  rm -rf "$STATE"
}

case "${1:-}" in
  start) start ;;
  stop) stop_quiet; echo "止めた" ;;
  restart) stop_quiet; start ;;
  *) echo "usage: $0 start|stop|restart" >&2; exit 2 ;;
esac
