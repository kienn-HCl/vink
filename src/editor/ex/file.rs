//! ファイルを読み書きするコマンドと、終了 (§4.4): `:w` `:q` `:e` `:enew`。

use std::path::{Path, PathBuf};

use kurbo::Point;

use crate::document::Document;
use crate::editor::{DONE, Editor, Error, ModeState, RunResult, info};
use crate::history::History;
use crate::svg;

impl Editor {
    /// `:w [file]` — 書き出す。`force` なら、別の既存ファイルも上書きする (§4.4)。
    pub(super) fn write(&mut self, argument: Option<&str>, force: bool) -> RunResult {
        let path = match argument {
            Some(argument) => PathBuf::from(argument),
            None => self
                .document
                .file
                .clone()
                .ok_or("no file name: use :w <file.svg>")?,
        };
        if !force && self.is_other_existing_file(&path) {
            return Err("file exists: use :w! to overwrite".into());
        }
        svg::write_file(&self.document, &path)
            .map_err(|error| Error::from(format!("write failed: {error}")))?;
        let written = format!("written: {}", path.display());
        self.document.file = Some(path);
        self.history.mark_saved();
        info(written)
    }

    /// `path` が、いま開いているファイルとは別の、既にあるファイルか。
    ///
    /// 同じファイルかは文字列ではなく実体で比べる (`a.svg` と `./a.svg` は同じ)。
    /// 実体を比べられないときは別とみなす。
    fn is_other_existing_file(&self, path: &Path) -> bool {
        if !path.exists() {
            return false;
        }
        let Some(current) = &self.document.file else {
            return true;
        };
        match (std::fs::canonicalize(current), std::fs::canonicalize(path)) {
            (Ok(current), Ok(target)) => current != target,
            _ => true,
        }
    }

    /// `:wq [file]` / `:x` — 書き出せたら終了する。
    pub(super) fn write_and_quit(&mut self, argument: Option<&str>, force: bool) -> RunResult {
        let result = self.write(argument, force)?;
        self.quit = true;
        Ok(result)
    }

    pub(super) fn request_quit(&mut self, force: bool) -> RunResult {
        if !force && self.is_modified() {
            return Err("unsaved changes: use :wq to save, :q! to discard".into());
        }
        self.quit = true;
        DONE
    }

    /// `:e file.svg` — SVG を読み込む (§4.4)。
    ///
    /// 読み込みは元のドキュメントを丸ごと置き換えるので、履歴も畳んで作り直す。
    /// 未保存の変更があるときは `:e!` でないと通さない (`:q` と同じ扱い)。
    pub(super) fn edit_file(&mut self, argument: Option<&str>, force: bool) -> RunResult {
        let path = PathBuf::from(argument.ok_or("usage: :e <file.svg>")?);
        if !force && self.is_modified() {
            return Err("unsaved changes: use :e! to discard".into());
        }
        let read =
            svg::read_file(&path).map_err(|error| Error::from(format!("read failed: {error}")))?;
        let count = read.document.leaf_count();
        let skipped = read.skipped;
        self.reset_document(read.document);
        // パスは長いと画面の端で切れる。飛ばした数が隠れないよう、数を先に出す。
        let lost = match skipped {
            0 => String::new(),
            n => format!(", {n} element(s) skipped"),
        };
        let message = format!("read {count} object(s){lost}: {}", path.display());
        self.document.file = Some(path);
        info(message)
    }

    /// `:enew` — 白紙から始める (§4.4)。
    pub(super) fn new_document(&mut self, force: bool) -> RunResult {
        if !force && self.is_modified() {
            return Err("unsaved changes: use :enew! to discard".into());
        }
        self.reset_document(Document::default());
        DONE
    }

    /// ドキュメントを差し替え、それに紐づく状態を初期化する。
    ///
    /// 履歴・選択・レジスタは古いドキュメントのオブジェクトを指しているので、
    /// 持ち越すと存在しない ID を触ることになる。
    fn reset_document(&mut self, document: Document) {
        self.document = document;
        self.history = History::default();
        self.last_selection.clear();
        self.register = None;
        self.last_edit = None;
        self.state = ModeState::Normal;
        self.pending = None;
        self.popup = None;
        self.cursor = self.clamp_to_grid(Point::new(
            self.document.canvas.width / 2.0,
            self.document.canvas.height / 2.0,
        ));
    }
}
