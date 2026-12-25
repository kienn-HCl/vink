//! テストの共通部品。モジュールをまたいで使うものだけを置く。

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::editor::Editor;
use crate::input::key::Key;

/// vim風記法の文字列を順に食わせる。
pub fn feed(editor: &mut Editor, keys: &str) {
    for key in Key::parse_seq(keys).unwrap() {
        editor.feed_key(key);
    }
}

/// テストごとの一時フォルダ。抜けるときに (テストが落ちても) 中身ごと消える。
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("vink-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// 中にファイルを1つ書き、そのパスを返す。
    pub fn file(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }
}

impl Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
