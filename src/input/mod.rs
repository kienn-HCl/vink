//! キー入力の解釈 (仕様書 §5)。
//!
//! - [`key`] — キーの内部表現と vim風記法の解釈
//! - [`keymap`] — モード別のキーマップ表
//! - [`command`] — モーション/オペレータ/確定コマンドの語彙
//! - [`parser`] — `[count][operator][count][motion]` のステートマシン
//! - [`from_winit`] — winit のキーイベントを内部表現に落とす境界

pub mod command;
pub mod from_winit;
pub mod key;
pub mod keymap;
pub mod parser;

pub use command::{
    Action, Display, DrawKind, JumpDirection, Motion, Operator, PasteHandle, SimpleAction, Target,
    TransformAmount, TransformVerb, ViewAction,
};
pub use parser::{Outcome, Parser};
