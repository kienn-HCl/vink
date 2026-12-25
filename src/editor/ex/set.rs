//! `:set` — 設定の登録表と、その処理 (§4.4)。

use super::value::{bad_color, no_font, parse_paint, parse_positive};
use crate::editor::popup::{PickerAction, StyleField, default_palette};
use crate::editor::{DONE, Editor, Error, RunResult};
use crate::input::Display;
use crate::text;

/// `:set` の値を取る設定 (`name=value`)。
pub(super) struct ValueSetting {
    pub(super) name: &'static str,
    set: fn(&mut Editor, &str) -> RunResult,
}

/// 値を取る設定の登録表。真偽の設定は [`Display::ALL`]。
///
/// 真偽の設定と名前が衝突しないよう、幅は `gridwidth` `strokewidth` と呼ぶ
/// (vim の `number` と `numberwidth` と同じ)。
pub(super) const VALUE_SETTINGS: &[ValueSetting] = &[
    ValueSetting {
        name: "gridwidth",
        set: |editor, value| {
            let width = parse_positive(value).ok_or("gridwidth must be a positive number")?;
            editor.grid = width;
            // 新しい格子の交点へ吸着し直す。
            editor.cursor = editor.clamp_to_grid(editor.cursor);
            DONE
        },
    },
    // ペン。既にあるオブジェクトは変えない。それは `:fill` `:stroke` の役目 (§9)。
    ValueSetting {
        name: "fill",
        set: |editor, value| editor.set_pen_color(StyleField::Fill, value),
    },
    ValueSetting {
        name: "stroke",
        set: |editor, value| editor.set_pen_color(StyleField::Stroke, value),
    },
    ValueSetting {
        name: "strokewidth",
        set: |editor, value| {
            editor.default_style.stroke_width =
                parse_positive(value).ok_or("strokewidth must be a positive number")?;
            DONE
        },
    },
    // 文字のペン (M13)。フォントは同梱か OS にあるものだけを受け、表記は見つかった名前に揃える。
    ValueSetting {
        name: "font",
        set: |editor, value| {
            editor.text_font = text::find_family(value).ok_or_else(|| no_font(value))?;
            DONE
        },
    },
    ValueSetting {
        name: "fontsize",
        set: |editor, value| {
            editor.text_size = parse_positive(value).ok_or("fontsize must be a positive number")?;
            DONE
        },
    },
    // 下敷きの濃さ。0 で紙の色に埋もれ、1 で元の色のまま出る。見え方の設定なので履歴には積まない。
    ValueSetting {
        name: "backgroundopacity",
        set: |editor, value| {
            editor.background_opacity =
                parse_opacity(value).ok_or("backgroundopacity must be between 0 and 1")?;
            DONE
        },
    },
];

/// 真偽の設定をどう変えるか (§4.4)。`opt` / `noopt` / `opt!` に対応する。
#[derive(Debug, Clone, Copy)]
pub(in crate::editor) enum BoolOption {
    On,
    Off,
    Toggle,
}

impl BoolOption {
    fn apply(self, current: bool) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Toggle => !current,
        }
    }
}

/// 下敷きの濃さ (0〜1) を読む。`NaN` は範囲の比較が偽になるので弾かれる。
fn parse_opacity(text: &str) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| (0.0..=1.0).contains(v))
}

impl Editor {
    /// `:set` — エディタの設定 (§4.4)。ペン (以後に描くもののスタイル) もここ。
    ///
    /// ドキュメントの編集ではないので履歴には積まない (vim の `:set` も undo できない)。
    pub(super) fn set_option(&mut self, argument: Option<&str>) -> RunResult {
        const USAGE: &str = "usage: :set gridwidth=N | fill=[#RRGGBB|none] | stroke=[#RRGGBB|none] \
                             | strokewidth=N | font=NAME | fontsize=N | backgroundopacity=N \
                             | [no]grid[!] | [no]ruler[!] | [no]focus[!] | [no]backgroundvisible[!]";
        let argument = argument.ok_or(USAGE)?;
        if let Some((name, value)) = argument.split_once('=') {
            let name = name.trim();
            let setting = VALUE_SETTINGS
                .iter()
                .find(|setting| setting.name == name)
                .ok_or_else(|| Error::from(format!("unknown option: {name}")))?;
            return (setting.set)(self, value.trim());
        }
        // 真偽の設定。`opt` / `noopt` / `opt!` の3つの形を受ける (vim と同じ)。
        let (name, action) = match argument.strip_suffix('!') {
            Some(name) => (name, BoolOption::Toggle),
            None => match argument.strip_prefix("no") {
                Some(name) => (name, BoolOption::Off),
                None => (argument, BoolOption::On),
            },
        };
        let display = Display::ALL
            .into_iter()
            .find(|display| display.name() == name)
            .ok_or_else(|| Error::from(format!("unknown option: {argument}")))?;
        self.set_display(display, action);
        DONE
    }

    /// 表示の切り替え (§6)。`:set grid` 系と `zr` `zg` の両方がここを通る。
    pub(in crate::editor) fn set_display(&mut self, display: Display, action: BoolOption) {
        let flag = match display {
            Display::Grid => &mut self.show_grid,
            Display::Ruler => &mut self.relative_ruler,
            Display::Focus => &mut self.focus,
            Display::BackgroundVisible => &mut self.show_background,
        };
        *flag = action.apply(*flag);
    }

    /// `:set fill=` / `:set stroke=` — ペンの色 (§4.4)。値を省くと色選択を開く (§4.5)。
    fn set_pen_color(&mut self, field: StyleField, value: &str) -> RunResult {
        if value.trim().is_empty() {
            if self.popup.is_some() {
                return Err("a popup is already open".into());
            }
            let current = field.get(&self.default_style);
            self.leave_command_line();
            self.open_picker(PickerAction::Pen(field), default_palette(), current)?;
            return DONE;
        }
        let paint = parse_paint(value).ok_or_else(|| bad_color(value))?;
        field.set(&mut self.default_style, paint);
        DONE
    }
}
