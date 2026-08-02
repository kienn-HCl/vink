//! vink — vim的なモーダル操作で描くキーボード主体のベクターお絵かきツール。
//!
//! 仕様は `vink-spec.md` を参照。現在の実装範囲は M1 (骨格): グリッド付きキャンバス、
//! ノーマルモードのカーソル移動、ステータスライン。

mod app;
mod document;
mod editor;
mod input;
mod mode;
mod render;
mod svg;

use std::error::Error;

use app::App;
use render::Painter;

fn main() -> Result<(), Box<dyn Error>> {
    let painter = Painter::new()?;
    App::new(painter).run()?;
    Ok(())
}
