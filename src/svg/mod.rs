//! ドキュメントの SVG 入出力 (仕様書 §4.4 の `:w` と `:e`)。
//!
//! 書き出し (`write.rs`) も読み込み (`read.rs`) も自前。読み込みは当初 usvg を
//! 使っていたが、usvg は `<rect>` や `<circle>` をすべてパスへ均すため、vink が図形として
//! 書き出したものを開き直すとパスへ降格してしまう。図形のまま往復させるには自前で読むしか
//! ない (§9)。

use std::io;
use std::path::Path;

use crate::document::Document;

mod read;
mod write;

pub use write::to_svg;

/// SVG の名前空間。
const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// Inkscape がロックの印 (`sodipodi:insensitive`) に使う名前空間。
const SODIPODI_NS: &str = "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd";

/// SVG 文書としてファイルに書き出す。
pub fn write_file(document: &Document, path: &Path) -> io::Result<()> {
    crate::safe_write::write(path, to_svg(document).as_bytes())
}

/// SVG ファイルを読み込む (§4.4 の `:e`)。
///
/// `<image>` がファイルを参照していれば、相対パスは SVG ファイルのあるディレクトリから引く。
/// 読めなかった要素の数も返し、`:e` の知らせに出す (§3.5)。
pub fn read_file(path: &Path) -> Result<ReadSvg, ReadError> {
    let text = std::fs::read_to_string(path).map_err(ReadError::Io)?;
    read::read_svg(&text, path.parent())
}

/// 読み込んだドキュメントと、読めずに飛ばした要素の数 (§3.5)。
#[derive(Debug)]
pub struct ReadSvg {
    pub document: Document,
    pub skipped: usize,
}

/// 読み込みに失敗した理由。
#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Parse(roxmltree::Error),
    /// ルート要素が `<svg>` でない。
    NotSvg,
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Parse(e) => write!(f, "{e}"),
            Self::NotSvg => f.write_str("not an SVG document"),
        }
    }
}

/// 文字列から読む (テスト用)。
#[cfg(test)]
pub fn from_svg(text: &str) -> Result<Document, ReadError> {
    read::read_svg(text, None).map(|read| read.document)
}

#[cfg(test)]
mod tests;
