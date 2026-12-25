//! ポップアップと色選択に渡された Lua の表を読む (§4.5)。
//!
//! 失敗の理由は英字の文字列で返す (ステータスラインに出るため)。

use std::collections::HashMap;

use mlua::{Function, LuaString, Table, Value};
use peniko::Color;

use super::Error;
use super::ex::parse_color;
use super::popup::DrawCommand;
use super::script::message_of;
use crate::input::key::{Key, KeyCode, KeyParseError};

/// 表の項目を読む。無ければ `nil`。
pub(super) fn field(table: &Table, name: &str) -> Result<Value, String> {
    table.get(name).map_err(|e| message_of(&e))
}

/// Lua の数 (整数か小数)。数でなければ `None`。
fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => Some(*n),
        Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

/// 色の文字列 (`#rrggbb` など)。
pub(super) fn parse_color_text(text: &LuaString) -> Result<Color, String> {
    let text = text.to_string_lossy();
    parse_color(&text).ok_or_else(|| format!("bad color: {}", text.trim()))
}

/// 窓の設定の必須の数値 (幅と高さ)。負でない有限の数だけを受ける。
pub(super) fn required_number(opts: &Table, name: &str) -> Result<f64, String> {
    let value = field(opts, name)?;
    if value.is_nil() {
        return Err(format!("{name} is required"));
    }
    let number = as_number(&value).ok_or_else(|| format!("{name} must be a number"))?;
    if !number.is_finite() {
        return Err(format!("{name} must be a finite number"));
    }
    if number < 0.0 {
        return Err(format!("{name} must not be negative"));
    }
    Ok(number)
}

/// 窓の設定の関数。無くてもよい。
pub(super) fn optional_function(opts: &Table, name: &str) -> Result<Option<Function>, String> {
    match field(opts, name)? {
        Value::Nil => Ok(None),
        Value::Function(function) => Ok(Some(function)),
        _ => Err(format!("{name} must be a function")),
    }
}

/// 窓の設定の必須の関数。
pub(super) fn required_function(opts: &Table, name: &str) -> Result<Function, String> {
    optional_function(opts, name)?.ok_or_else(|| format!("{name} must be a function"))
}

/// `keys` の表を、1打鍵と関数の組に直す。
///
/// キーは vim 記法の1打鍵だけ (`"h"` `"<Tab>"` など)。Esc と Enter は別に扱うので受け付けない。
pub(super) fn parse_keys(opts: &Table) -> Result<HashMap<Key, Function>, String> {
    let table = match field(opts, "keys")? {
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
pub(super) fn parse_draw_commands(value: Value) -> Result<Vec<DrawCommand>, Error> {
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
    let kind = string(&table, "kind")?;
    match kind.as_str() {
        "fill" => {
            let (x, y, w, h) = area(&table)?;
            let color = color(&table)?;
            Ok(DrawCommand::Fill { x, y, w, h, color })
        }
        "frame" => {
            let (x, y, w, h) = area(&table)?;
            let color = color(&table)?;
            Ok(DrawCommand::Frame { x, y, w, h, color })
        }
        "swatch" => {
            let (x, y, w, h) = area(&table)?;
            let color = color(&table)?;
            Ok(DrawCommand::Swatch { x, y, w, h, color })
        }
        "line" => {
            let value = field(&table, "width")?;
            let width = if value.is_nil() {
                1.0
            } else {
                as_number(&value).ok_or("'width' must be a number")?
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
            let text = string(&table, "text")?;
            Ok(DrawCommand::Text {
                x: number(&table, "x")?,
                y: number(&table, "y")?,
                text,
                color: color(&table)?,
            })
        }
        other => Err(format!("unknown kind: {other}")),
    }
}

// 描画コマンドの項目。どれも必須で、エラー文では項目の名前を引用符で囲む。

fn string(table: &Table, name: &str) -> Result<String, String> {
    match field(table, name)? {
        Value::String(text) => Ok(text.to_string_lossy()),
        Value::Nil => Err(format!("missing '{name}'")),
        _ => Err(format!("'{name}' must be a string")),
    }
}

fn number(table: &Table, name: &str) -> Result<f64, String> {
    let value = field(table, name)?;
    if value.is_nil() {
        return Err(format!("missing '{name}'"));
    }
    let number = as_number(&value).ok_or_else(|| format!("'{name}' must be a number"))?;
    if !number.is_finite() {
        return Err(format!("'{name}' must be a finite number"));
    }
    Ok(number)
}

/// 幅や高さ。負は受けない。
fn size(table: &Table, name: &str) -> Result<f64, String> {
    let value = number(table, name)?;
    if value < 0.0 {
        return Err(format!("'{name}' must not be negative"));
    }
    Ok(value)
}

/// 矩形の範囲 (`x` `y` `w` `h`)。
fn area(table: &Table) -> Result<(f64, f64, f64, f64), String> {
    Ok((
        number(table, "x")?,
        number(table, "y")?,
        size(table, "w")?,
        size(table, "h")?,
    ))
}

fn color(table: &Table) -> Result<Color, String> {
    match field(table, "color")? {
        Value::String(text) => parse_color_text(&text),
        Value::Nil => Err("missing 'color'".into()),
        _ => Err("'color' must be a color string".into()),
    }
}
