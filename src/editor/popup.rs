//! ポップアップと色選択 (§4.5、§6)。
//!
//! ポップアップはキャンバス面の中央に重ねるモーダルの窓で、開いているあいだは入力を
//! 一手に受ける。モードそのものではないので [`ModeState`](super::ModeState) には入れず、
//! 下のモード (ビジュアルなら選択集合) はそのまま残す。
//!
//! 中身は Lua が返す描画コマンドの列 ([`DrawCommand`]) を描く。Lua の関数は
//! [`mlua::Function`] のまま持ち、開いたときとキーの処理のあとにだけ呼ぶ (§9)。
//! 色選択は組み込みのポップアップで、同じ [`Popup`] の形に描画コマンドを並べて表す。

use std::collections::HashMap;

use mlua::{Function, Table, Value};
use peniko::Color;

use super::ex::parse_color;
use super::script::message_of;
use super::{DONE, Editor, Error, ObjectId, RunResult};
use crate::document::Document;
use crate::input::key::{Key, KeyCode, KeyParseError};

/// 描画コマンド。座標は論理px、原点は内容の左上 (§4.5)。
#[derive(Debug, Clone)]
pub enum DrawCommand {
    Fill {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: Color,
    },
    Frame {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: Color,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        color: Color,
        width: f64,
    },
    Text {
        x: f64,
        y: f64,
        text: String,
        color: Color,
    },
    Swatch {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: Color,
    },
}

/// 開いているポップアップ。描画に使うのは title / width / height / commands。
pub struct Popup {
    pub title: Option<String>,
    /// 内容の幅と高さ (論理px)。枠と余白はホストが足す (§4.5)。
    pub width: f64,
    pub height: f64,
    pub commands: Vec<DrawCommand>,
    body: PopupBody,
}

enum PopupBody {
    Lua(LuaPopup),
    Picker(Picker),
}

/// `vink.popup` で開いた窓。コールバックは Lua の関数をそのまま持つ。
struct LuaPopup {
    state: Table,
    render: Function,
    keys: HashMap<Key, Function>,
    on_confirm: Option<Function>,
    on_cancel: Option<Function>,
}

/// 色選択の窓 (§4.5)。組み込みの色選択と `vink.pick_color` が同じものを使う。
struct Picker {
    colors: Vec<Color>,
    selected: usize,
    action: PickerAction,
}

/// 色選択を確定・取り消ししたときの行き先。
#[derive(Clone)]
pub(super) enum PickerAction {
    /// `vink.pick_color`。確定で `on_confirm(hex)`、取り消しで `on_cancel()`。
    Lua {
        on_confirm: Function,
        on_cancel: Option<Function>,
    },
    /// `:fill` / `:stroke`。確定で同じ色の `:` コマンドを打ったのと同じ編集をする。
    Style(StyleField),
    /// `:set fill=` / `:set stroke=`。確定でペンを変える (履歴に積まない)。
    Pen(StyleField),
}

/// 塗りか線か。`:fill` / `:stroke` と `:set fill=` / `:stroke=` で使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StyleField {
    Fill,
    Stroke,
}

impl StyleField {
    fn word(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Stroke => "stroke",
        }
    }

    pub(super) fn get(self, style: &crate::document::Style) -> Option<Color> {
        match self {
            Self::Fill => style.fill,
            Self::Stroke => style.stroke,
        }
    }

    pub(super) fn set(self, style: &mut crate::document::Style, paint: Option<Color>) {
        match self {
            Self::Fill => style.fill = paint,
            Self::Stroke => style.stroke = paint,
        }
    }
}

/// 色選択の格子の列数 (§4.5)。
const PICKER_COLUMNS: usize = 8;
/// 色の見本の大きさと間隔 (論理px)。
const PICKER_SWATCH: f64 = 22.0;
const PICKER_GAP: f64 = 4.0;
/// 選んでいる見本を囲む枠の色。暗い背景でも明るい色でも見える白。
const PICKER_SELECTED: Color = Color::from_rgb8(0xff, 0xff, 0xff);

impl Popup {
    fn lua(title: Option<String>, width: f64, height: f64, body: LuaPopup) -> Self {
        Self {
            title,
            width,
            height,
            commands: Vec::new(),
            body: PopupBody::Lua(body),
        }
    }
}

impl Picker {
    /// 既定の32色 — 灰8色と彩度の高い色24色を 8×4 に並べる (§4.5)。
    fn default_palette() -> Vec<Color> {
        let mut colors = Vec::with_capacity(32);
        for i in 0..8u8 {
            let v = (u16::from(i) * 255 / 7) as u8;
            colors.push(Color::from_rgb8(v, v, v));
        }
        for i in 0..24u8 {
            let (r, g, b) = hsv_to_rgb(f32::from(i) * 15.0, 0.9, 0.95);
            colors.push(Color::from_rgb8(r, g, b));
        }
        colors
    }

    fn new(colors: Vec<Color>, current: Option<Color>, action: PickerAction) -> Self {
        let selected = current
            .and_then(|color| {
                let wanted = color.to_rgba8();
                colors.iter().position(|c| c.to_rgba8() == wanted)
            })
            .unwrap_or(0);
        Self {
            colors,
            selected,
            action,
        }
    }

    fn selected_color(&self) -> Color {
        self.colors[self.selected]
    }

    /// 今の選択から描画コマンドと題を作る。題は選んでいる色の `#rrggbb`。
    fn commands(&self) -> (String, f64, f64, Vec<DrawCommand>) {
        let rows = self.colors.len().div_ceil(PICKER_COLUMNS).max(1);
        let width =
            PICKER_COLUMNS as f64 * PICKER_SWATCH + (PICKER_COLUMNS - 1) as f64 * PICKER_GAP;
        let height = rows as f64 * PICKER_SWATCH + (rows - 1) as f64 * PICKER_GAP;
        let mut commands = Vec::with_capacity(self.colors.len() + 1);
        for (index, &color) in self.colors.iter().enumerate() {
            let (col, row) = (index % PICKER_COLUMNS, index / PICKER_COLUMNS);
            commands.push(DrawCommand::Swatch {
                x: col as f64 * (PICKER_SWATCH + PICKER_GAP),
                y: row as f64 * (PICKER_SWATCH + PICKER_GAP),
                w: PICKER_SWATCH,
                h: PICKER_SWATCH,
                color,
            });
        }
        let (col, row) = (
            self.selected % PICKER_COLUMNS,
            self.selected / PICKER_COLUMNS,
        );
        commands.push(DrawCommand::Frame {
            x: col as f64 * (PICKER_SWATCH + PICKER_GAP) - 1.0,
            y: row as f64 * (PICKER_SWATCH + PICKER_GAP) - 1.0,
            w: PICKER_SWATCH + 2.0,
            h: PICKER_SWATCH + 2.0,
            color: PICKER_SELECTED,
        });
        (hex_color(self.selected_color()), width, height, commands)
    }

    fn popup(self) -> Popup {
        let (title, width, height, commands) = self.commands();
        Popup {
            title: Some(title),
            width,
            height,
            commands,
            body: PopupBody::Picker(self),
        }
    }

    /// hjkl と矢印で選択を動かす。端では止まる。動いたら true。
    fn move_selection(&mut self, key: Key) -> bool {
        let count = self.colors.len();
        let at = self.selected;
        let next = match (key.code, key.ctrl) {
            (KeyCode::Char('h'), false) | (KeyCode::Left, _) => {
                if !at.is_multiple_of(PICKER_COLUMNS) {
                    at - 1
                } else {
                    at
                }
            }
            (KeyCode::Char('l'), false) | (KeyCode::Right, _) => {
                if at + 1 < count && at % PICKER_COLUMNS + 1 < PICKER_COLUMNS {
                    at + 1
                } else {
                    at
                }
            }
            (KeyCode::Char('k'), false) | (KeyCode::Up, _) => {
                if at >= PICKER_COLUMNS {
                    at - PICKER_COLUMNS
                } else {
                    at
                }
            }
            (KeyCode::Char('j'), false) | (KeyCode::Down, _) => {
                if at + PICKER_COLUMNS < count {
                    at + PICKER_COLUMNS
                } else {
                    at
                }
            }
            _ => at,
        };
        self.selected = next;
        next != at
    }
}

/// HSV (h は度、s と v は 0..=1) を RGB に直す。既定の色表を作るためだけのもの。
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let c = v * s;
    let sector = h / 60.0;
    let x = c * (1.0 - (sector % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match sector.floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (byte(r), byte(g), byte(b))
}

/// `#rrggbb` の小文字。題とコールバックに渡す。
pub(super) fn hex_color(color: Color) -> String {
    let c = color.to_rgba8();
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// 既定の色表 (8列×4行)。組み込みの色選択と `vink.pick_color` が使う。
pub(super) fn default_palette() -> Vec<Color> {
    Picker::default_palette()
}

/// 暗黙の対象のうち最初の図形の、塗りか線の色。色選択の最初の選択に使う。
pub(super) fn current_color(
    document: &Document,
    targets: &[ObjectId],
    field: StyleField,
) -> Option<Color> {
    for id in document.outermost(targets) {
        if let Some(leaf) = document.leaves_in(id).next() {
            return field.get(&leaf.object.style);
        }
    }
    None
}

impl Editor {
    /// 開いているポップアップ。描画に使う。
    pub fn popup(&self) -> Option<&Popup> {
        self.popup.as_ref()
    }

    /// 色選択の窓を開く。組み込みの色選択と `vink.pick_color` の両方がここを通る。
    pub(super) fn open_picker(
        &mut self,
        action: PickerAction,
        colors: Vec<Color>,
        current: Option<Color>,
    ) -> Result<(), Error> {
        if self.popup.is_some() {
            return Err("a popup is already open".into());
        }
        if colors.is_empty() {
            return Err("colors must not be empty".into());
        }
        // コマンドラインやユーザーコマンドから開いたなら、入る前のモードへ抜けておく。
        // 取り消しでビジュアルと選択へ戻れるようにするため。
        self.leave_command_line();
        let picker = Picker::new(colors, current, action);
        self.popup = Some(picker.popup());
        Ok(())
    }

    /// ポップアップが開いているあいだの打鍵。開いていなければ何もしない。
    ///
    /// モードの表は引かない。Enter / Esc 以外は `keys` に無ければ黙って捨てる。
    pub(super) fn feed_popup_key(&mut self, key: Key) -> RunResult {
        if self.popup.is_none() {
            return DONE;
        }
        match key.code {
            KeyCode::Esc => return self.popup_escape(),
            KeyCode::Enter => return self.popup_confirm(),
            _ => {}
        }
        match self.popup.as_ref().map(|popup| &popup.body) {
            Some(PopupBody::Lua(_)) => self.popup_lua_key(key),
            Some(PopupBody::Picker(_)) => {
                self.popup_picker_key(key);
                DONE
            }
            None => DONE,
        }
    }

    /// Lua のポップアップの、Enter / Esc 以外の打鍵。
    fn popup_lua_key(&mut self, key: Key) -> RunResult {
        let (handler, state, render) = {
            let Some(Popup {
                body: PopupBody::Lua(lua),
                ..
            }) = self.popup.as_ref()
            else {
                return DONE;
            };
            let Some(handler) = lua.keys.get(&key).cloned() else {
                return DONE;
            };
            (handler, lua.state.clone(), lua.render.clone())
        };
        // 窓は開いたまま呼ぶ。中で vink.ex が失敗すれば窓は開いたまま知らせる。
        let (value, printed) = self.call_script_callback(&handler, Value::Table(state.clone()))?;
        if matches!(&value, Value::String(text) if text.to_string_lossy() == "close") {
            self.popup = None;
            return Ok(printed);
        }
        let (commands, rendered) = self.render_lua_popup(&render, state)?;
        if let Some(Popup {
            body: PopupBody::Lua(_),
            commands: current,
            ..
        }) = self.popup.as_mut()
        {
            *current = commands;
        }
        Ok(printed.or(rendered))
    }

    /// 色選択の、Enter / Esc 以外の打鍵。選び直したら描画コマンドを作り直す。
    fn popup_picker_key(&mut self, key: Key) {
        let updated = {
            let Some(Popup {
                body: PopupBody::Picker(picker),
                ..
            }) = self.popup.as_mut()
            else {
                return;
            };
            if !picker.move_selection(key) {
                return;
            }
            picker.commands()
        };
        let (title, width, height, commands) = updated;
        if let Some(popup) = self.popup.as_mut() {
            popup.title = Some(title);
            popup.width = width;
            popup.height = height;
            popup.commands = commands;
        }
    }

    /// Esc — `on_cancel` を呼んでから閉じる。コールバックが失敗したら窓は開いたまま。
    fn popup_escape(&mut self) -> RunResult {
        let (callback, state) = match self.popup.as_ref().map(|popup| &popup.body) {
            Some(PopupBody::Lua(lua)) => (lua.on_cancel.clone(), Some(lua.state.clone())),
            Some(PopupBody::Picker(picker)) => match &picker.action {
                PickerAction::Lua { on_cancel, .. } => (on_cancel.clone(), None),
                // 組み込みの色選択は取り消しても何も変えない。ビジュアルならそのまま残る。
                PickerAction::Style(_) | PickerAction::Pen(_) => {
                    self.popup = None;
                    return DONE;
                }
            },
            None => return DONE,
        };
        if let Some(callback) = callback {
            let result = match state {
                Some(state) => self.call_script_callback(&callback, Value::Table(state)),
                None => self.call_script_callback(&callback, ()),
            };
            match result {
                Ok((_, printed)) => {
                    self.popup = None;
                    Ok(printed)
                }
                Err(error) => Err(error),
            }
        } else {
            self.popup = None;
            DONE
        }
    }

    /// Enter — 閉じてから確定の処理をする。エラーは閉じたあとに出す。
    fn popup_confirm(&mut self) -> RunResult {
        let Some(popup) = self.popup.take() else {
            return DONE;
        };
        match popup.body {
            PopupBody::Lua(lua) => match lua.on_confirm {
                Some(callback) => {
                    let (_, printed) =
                        self.call_script_callback(&callback, Value::Table(lua.state))?;
                    Ok(printed)
                }
                None => DONE,
            },
            PopupBody::Picker(picker) => self.confirm_picker(picker),
        }
    }

    fn confirm_picker(&mut self, picker: Picker) -> RunResult {
        let hex = hex_color(picker.selected_color());
        match picker.action {
            PickerAction::Lua { on_confirm, .. } => {
                let (_, printed) = self.call_script_callback(&on_confirm, hex)?;
                Ok(printed)
            }
            // `:fill #rrggbb` / `:stroke #rrggbb` を打ったのと同じ編集にする
            // (1回の undo、選択は確定で消費、`.` でも繰り返せる)。
            PickerAction::Style(field) => {
                self.run(super::Action::Ex(format!("{} {hex}", field.word())))
            }
            PickerAction::Pen(field) => {
                let color = parse_color(&hex).unwrap_or(Color::BLACK);
                field.set(&mut self.default_style, Some(color));
                self.consume_selection();
                DONE
            }
        }
    }

    /// Lua の `render(state)` を呼び、描画コマンドに直す。
    fn render_lua_popup(
        &mut self,
        render: &Function,
        state: Table,
    ) -> Result<(Vec<DrawCommand>, Option<String>), Error> {
        let (value, printed) = self.call_script_callback(render, Value::Table(state))?;
        let commands = parse_draw_commands(value)?;
        Ok((commands, printed))
    }

    /// `vink.popup(opts)`。描画コマンドを確かめてから窓を開く。
    pub(super) fn open_lua_popup(&mut self, opts: Table) -> Result<(), String> {
        if self.popup.is_some() {
            return Err("a popup is already open".into());
        }
        let width = required_number(&opts, "width")?;
        let height = required_number(&opts, "height")?;
        let title = match opts.get::<Value>("title").map_err(|e| message_of(&e))? {
            Value::Nil => None,
            Value::String(text) => Some(text.to_string_lossy()),
            _ => return Err("title must be a string".into()),
        };
        let state = match opts.get::<Value>("state").map_err(|e| message_of(&e))? {
            Value::Nil => self
                .script
                .as_ref()
                .ok_or("no script state")?
                .lua
                .create_table()
                .map_err(|e| message_of(&e))?,
            Value::Table(table) => table,
            _ => return Err("state must be a table".into()),
        };
        let render = match opts.get::<Value>("render").map_err(|e| message_of(&e))? {
            Value::Function(function) => function,
            _ => return Err("render must be a function".into()),
        };
        let keys = parse_keys(&opts)?;
        let on_confirm = optional_function(&opts, "on_confirm")?;
        let on_cancel = optional_function(&opts, "on_cancel")?;

        let lua = LuaPopup {
            state: state.clone(),
            render: render.clone(),
            keys,
            on_confirm,
            on_cancel,
        };
        // 先に置いてから render を呼ぶ。render の中で別の窓を開こうとしたらエラーにするため。
        self.leave_command_line();
        self.popup = Some(Popup::lua(title, width, height, lua));
        match self.render_lua_popup(&render, state) {
            Ok((commands, _printed)) => {
                if let Some(popup) = self.popup.as_mut() {
                    popup.commands = commands;
                }
                Ok(())
            }
            Err(error) => {
                self.popup = None;
                Err(error.to_string())
            }
        }
    }
}

/// `opts` の必須の数値 (幅と高さ)。負でない有限の数だけを受ける。
fn required_number(opts: &Table, field: &str) -> Result<f64, String> {
    let value = opts.get::<Value>(field).map_err(|e| message_of(&e))?;
    let number = match value {
        Value::Number(n) => n,
        Value::Integer(i) => i as f64,
        Value::Nil => return Err(format!("{field} is required")),
        _ => return Err(format!("{field} must be a number")),
    };
    if !number.is_finite() {
        return Err(format!("{field} must be a finite number"));
    }
    if number < 0.0 {
        return Err(format!("{field} must not be negative"));
    }
    Ok(number)
}

fn optional_function(opts: &Table, field: &str) -> Result<Option<Function>, String> {
    match opts.get::<Value>(field).map_err(|e| message_of(&e))? {
        Value::Nil => Ok(None),
        Value::Function(function) => Ok(Some(function)),
        _ => Err(format!("{field} must be a function")),
    }
}

/// `keys` の表を、1打鍵と関数の組に直す。
///
/// キーは vim 記法の1打鍵だけ (`"h"` `"<Tab>"` など)。Esc と Enter は別に扱うので受け付けない。
fn parse_keys(opts: &Table) -> Result<HashMap<Key, Function>, String> {
    let table = match opts.get::<Value>("keys").map_err(|e| message_of(&e))? {
        Value::Nil => return Ok(HashMap::new()),
        Value::Table(table) => table,
        _ => return Err("keys must be a table".into()),
    };
    let mut keys = HashMap::new();
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair.map_err(|e| message_of(&e))?;
        let Value::String(text) = key else {
            return Err("keys must be keyed by key notation strings".into());
        };
        let notation = text.to_string_lossy();
        let parsed = Key::parse_seq(&notation).map_err(|error| match error {
            KeyParseError::UnterminatedAngle(_) => format!("bad key: {notation}"),
            KeyParseError::UnknownKey(_) => format!("unknown key: {notation}"),
        })?;
        let [key] = parsed.as_slice() else {
            return Err(format!("keys must be single keys: {notation}"));
        };
        if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
            return Err(format!(
                "Esc and Enter are handled by the popup: {notation}"
            ));
        }
        let Value::Function(function) = value else {
            return Err(format!("key handler must be a function: {notation}"));
        };
        keys.insert(*key, function);
    }
    Ok(keys)
}

/// `render` が返した値を描画コマンドの列に直す。
fn parse_draw_commands(value: Value) -> Result<Vec<DrawCommand>, Error> {
    let Value::Table(table) = value else {
        return Err("render must return a list of draw commands".into());
    };
    let mut commands = Vec::new();
    for (index, item) in table.sequence_values::<Value>().enumerate() {
        let item = item.map_err(|e| Error::from(message_of(&e)))?;
        let command = parse_draw_command(item)
            .map_err(|reason| Error::from(format!("draw command {}: {reason}", index + 1)))?;
        commands.push(command);
    }
    Ok(commands)
}

fn parse_draw_command(value: Value) -> Result<DrawCommand, String> {
    let Value::Table(table) = value else {
        return Err("command must be a table".into());
    };
    let kind = match table.get::<Value>("kind").map_err(|e| message_of(&e))? {
        Value::String(text) => text.to_string_lossy(),
        Value::Nil => return Err("missing 'kind'".into()),
        _ => return Err("'kind' must be a string".into()),
    };
    match kind.as_str() {
        "fill" => Ok(DrawCommand::Fill {
            x: number(&table, "x")?,
            y: number(&table, "y")?,
            w: size(&table, "w")?,
            h: size(&table, "h")?,
            color: color(&table)?,
        }),
        "frame" => Ok(DrawCommand::Frame {
            x: number(&table, "x")?,
            y: number(&table, "y")?,
            w: size(&table, "w")?,
            h: size(&table, "h")?,
            color: color(&table)?,
        }),
        "line" => {
            let width = match table.get::<Value>("width").map_err(|e| message_of(&e))? {
                Value::Nil => 1.0,
                Value::Number(n) => n,
                Value::Integer(i) => i as f64,
                _ => return Err("'width' must be a number".into()),
            };
            if !width.is_finite() || width <= 0.0 {
                return Err("'width' must be a positive number".into());
            }
            Ok(DrawCommand::Line {
                x1: number(&table, "x1")?,
                y1: number(&table, "y1")?,
                x2: number(&table, "x2")?,
                y2: number(&table, "y2")?,
                color: color(&table)?,
                width,
            })
        }
        "text" => {
            let text = match table.get::<Value>("text").map_err(|e| message_of(&e))? {
                Value::String(text) => text.to_string_lossy(),
                Value::Nil => return Err("missing 'text'".into()),
                _ => return Err("'text' must be a string".into()),
            };
            Ok(DrawCommand::Text {
                x: number(&table, "x")?,
                y: number(&table, "y")?,
                text,
                color: color(&table)?,
            })
        }
        "swatch" => Ok(DrawCommand::Swatch {
            x: number(&table, "x")?,
            y: number(&table, "y")?,
            w: size(&table, "w")?,
            h: size(&table, "h")?,
            color: color(&table)?,
        }),
        other => Err(format!("unknown kind: {other}")),
    }
}

fn number(table: &Table, field: &str) -> Result<f64, String> {
    match table.get::<Value>(field).map_err(|e| message_of(&e))? {
        Value::Number(n) => finite(n, field),
        Value::Integer(i) => finite(i as f64, field),
        Value::Nil => Err(format!("missing '{field}'")),
        _ => Err(format!("'{field}' must be a number")),
    }
}

fn finite(value: f64, field: &str) -> Result<f64, String> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("'{field}' must be a finite number"))
    }
}

fn size(table: &Table, field: &str) -> Result<f64, String> {
    let value = number(table, field)?;
    if value < 0.0 {
        return Err(format!("'{field}' must not be negative"));
    }
    Ok(value)
}

fn color(table: &Table) -> Result<Color, String> {
    match table.get::<Value>("color").map_err(|e| message_of(&e))? {
        Value::String(text) => {
            let text = text.to_string_lossy();
            parse_color(&text).ok_or_else(|| format!("bad color: {}", text.trim()))
        }
        Value::Nil => Err("missing 'color'".into()),
        _ => Err("'color' must be a color string".into()),
    }
}
