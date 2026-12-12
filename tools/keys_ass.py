#!/usr/bin/env python3
"""drive.sh が送ったキーを、動画に焼き込む ASS 字幕にする。

vim の解説動画によくある「打ったキーが右下に流れる」表示。vink 本体には何も足さず、
drive.sh が wtype に渡した時刻表 (開始時刻 + 先頭の空打ち 300ms + 1キーごとの間隔) から
各キーの時刻を計算する。

使い方: keys_ass.py <動画> <出力.ass> <録画開始> <wtype開始> <間隔ms> -- <キー...>
  録画開始・wtype開始は `date +%s.%N` の値。キーは drive.sh と同じ記法。
"""

import json
import subprocess
import sys

# drive.sh が打鍵の前に置く Shift の空打ちと待ち (`-k Shift_L -s 300`)。
LEAD_IN = 0.3
# これだけ打鍵が途切れたら表示を消し、並びも空にする。
IDLE = 2.0
# 一度に並べる打鍵の数。
KEEP = 10

SPECIAL = {
    "space": "␣",
    "Escape": "<Esc>",
    "Return": "<CR>",
    "BackSpace": "<BS>",
    "Tab": "<Tab>",
    "Up": "<Up>",
    "Down": "<Down>",
    "Left": "<Left>",
    "Right": "<Right>",
}


def label(arg: str) -> str:
    """drive.sh の記法を、vink のキー記法 (src/input/key.rs) に寄せた表示に直す。"""
    if arg.startswith("@"):
        name = arg[1:]
        return SPECIAL.get(name, f"<{name}>")
    if len(arg) == 2 and arg[0] == "^":
        return f"<C-{arg[1]}>"
    return arg


def ass_escape(text: str) -> str:
    return text.replace("\\", "\\\\").replace("{", "\\{").replace("}", "\\}")


def timestamp(t: float) -> str:
    t = max(t, 0.0)
    cs = round(t * 100)
    h, cs = divmod(cs, 360000)
    m, cs = divmod(cs, 6000)
    s, cs = divmod(cs, 100)
    return f"{h}:{m:02}:{s:02}.{cs:02}"


def video_size(path: str) -> tuple[int, int]:
    out = subprocess.run(
        ["ffprobe", "-v", "error", "-select_streams", "v:0",
         "-show_entries", "stream=width,height", "-of", "json", path],
        check=True, capture_output=True, text=True,
    ).stdout
    stream = json.loads(out)["streams"][0]
    return stream["width"], stream["height"]


def main() -> None:
    args = sys.argv[1:]
    sep = args.index("--")
    video, out, rec_start, keys_start, delay_ms = args[:sep]
    keys = args[sep + 1:]

    first = float(keys_start) - float(rec_start) + LEAD_IN
    step = float(delay_ms) / 1000
    times = [first + i * step for i in range(len(keys))]

    width, height = video_size(video)
    # 下端のステータスラインに重ならないよう、その上に置く。
    margin_v = max(36, height // 18)
    size = max(18, height // 26)
    # 箱の内側の余白。縁は、ひとまわり大きい明るい箱を下の層に敷いて作る
    # (白いキャンバスの上でも暗い縁の上でも境目が見えるように)。
    pad = max(6, size // 4)

    lines = [
        "[Script Info]",
        "ScriptType: v4.00+",
        f"PlayResX: {width}",
        f"PlayResY: {height}",
        "WrapStyle: 2",
        "",
        "[V4+ Styles]",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
        "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, "
        "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding",
        # BorderStyle 3 = 文字の背後に箱を敷く (箱の色は OutlineColour、余白は Outline)。
        # 色は &HAABBGGRR。箱は不透明にする。半透明だと vink の暗い縁に溶けて
        # どこからどこまでが表示なのか分からなかった。
        f"Style: Frame,DejaVu Sans Mono,{size},&H00A0A0A0,&H00A0A0A0,&H00A0A0A0,"
        f"&H00A0A0A0,0,0,0,0,100,100,0,0,3,{pad + 2},0,3,24,24,{margin_v},1",
        f"Style: Keys,DejaVu Sans Mono,{size},&H00F0F0F0,&H00F0F0F0,&H00181818,"
        f"&H00181818,0,0,0,0,100,100,0,0,3,{pad},0,3,24,24,{margin_v},1",
        "",
        "[Events]",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text",
    ]

    shown: list[str] = []
    for i, (t, key) in enumerate(zip(times, keys)):
        if i > 0 and t - times[i - 1] > IDLE:
            shown = []
        shown = (shown + [label(key)])[-KEEP:]
        nxt = times[i + 1] if i + 1 < len(times) else None
        end = t + IDLE if nxt is None or nxt - t > IDLE else nxt
        older = " ".join(ass_escape(k) for k in shown[:-1])
        newest = ass_escape(shown[-1])
        text = (older + " " if older else "") + "{\\c&H40D0FF&\\b1}" + newest
        span = f"{timestamp(t)},{timestamp(end)}"
        lines.append(f"Dialogue: 0,{span},Frame,,0,0,0,,{text}")
        lines.append(f"Dialogue: 1,{span},Keys,,0,0,0,,{text}")

    with open(out, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
