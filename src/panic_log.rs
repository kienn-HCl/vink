//! 落ちたときの手がかりを残す。
//!
//! Windows の release ビルドはコンソールを持たない (`windows_subsystem = "windows"`) ので、
//! パニックしても画面に何も出ないまま消える。内容をファイルにも書いておく。

use std::backtrace::Backtrace;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// 書き出す先のファイル名。
const LOG_NAME: &str = "vink-panic.log";

/// パニックの内容をファイルにも残すようにする。既定の表示はそのまま残す。
pub fn install() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write_log(info);
        previous(info);
    }));
}

fn write_log(info: &PanicHookInfo<'_>) {
    let Some(mut file) = open_log() else { return };
    // 時刻の整形は標準ライブラリにないので、epoch 秒をそのまま置く。
    // 追記していくので、何度目の起動のものかが分かればよい。
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let _ = writeln!(
        file,
        "--- vink {} panic (epoch {seconds}) ---\n{info}\n{}",
        env!("CARGO_PKG_VERSION"),
        Backtrace::force_capture()
    );
}

/// 実行ファイルの隣に置く。展開したフォルダを見ればすぐ見つかる。
///
/// そこに書けない置き方 (Program Files など) もあるので、駄目なら一時ディレクトリへ。
fn open_log() -> Option<File> {
    [log_beside_exe(), Some(std::env::temp_dir().join(LOG_NAME))]
        .into_iter()
        .flatten()
        .find_map(|path| OpenOptions::new().create(true).append(true).open(path).ok())
}

fn log_beside_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(LOG_NAME))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 書ける場所が必ず1つ見つかる() {
        // 実行ファイルの隣が駄目でも一時ディレクトリがある。
        assert!(open_log().is_some());
    }

    #[test]
    fn 実行ファイルの隣を第一候補にする() {
        let path = log_beside_exe().expect("実行ファイルのパスが取れない");
        assert_eq!(path.file_name().unwrap(), LOG_NAME);
        assert_eq!(
            path.parent(),
            std::env::current_exe().unwrap().parent(),
            "実行ファイルと同じディレクトリを指していない"
        );
    }
}
