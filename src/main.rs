//! vink — vim的なモーダル操作で描くキーボード主体のベクターお絵かきツール。
//!
//! 仕様は `vink-spec.md` を参照。現在の実装範囲は M8 (ビュー) まで。

mod app;
mod cmdline;
mod document;
mod editor;
mod hint;
mod history;
mod input;
mod mode;
mod render;
mod svg;
mod view;

use std::error::Error;

use app::App;
use render::Painter;

fn main() -> Result<(), Box<dyn Error>> {
    let painter = Painter::new()?;
    App::new(painter).run()?;
    Ok(())
}
