// Windows でコンソール窓を連れてこない。GUI アプリなので、ダブルクリックで
// 黒い窓が付いてくるのはおかしい。debug ビルドでは付けたままにして、開発中は
// ログをそのまま読めるようにする。release で落ちたときの手がかりは
// [`panic_log`] がファイルに残す。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! vink — vim的なモーダル操作で描くキーボード主体のベクターお絵かきツール。
//!
//! 仕様は `vink-spec.md` を参照。M15 まで実装済み。

mod app;
mod cmdline;
mod document;
mod editor;
mod hint;
mod history;
mod image;
mod ime;
mod input;
mod mode;
mod panic_log;
mod pointer;
mod render;
mod safe_write;
mod svg;
#[cfg(test)]
mod test_support;
mod text;
mod view;

use std::error::Error;

use app::App;
use render::Painter;

fn main() -> Result<(), Box<dyn Error>> {
    panic_log::install();
    let painter = Painter::new()?;
    App::new(painter).run()?;
    Ok(())
}
