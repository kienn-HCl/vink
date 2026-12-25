//! ファイルの保存 (仕様書 §9 の「保存は、同じフォルダの一時ファイルに書いてから置き換える」)。
//!
//! 直接上書きすると、途中で落ちたりディスクが一杯になったりしたときに前の内容まで失う。
//! 同じフォルダに一時ファイルを書いてから置き換えることで、元のファイルは最後まで無傷で残る。
//! 置き換えると困るもの (通常のファイルでないもの、ハードリンク、所有者が変わるもの、
//! 一時ファイルを作れないフォルダ) は今までどおり直接書く。

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

/// ファイルを書き出す。可能なら一時ファイル経由で置き換える。
pub fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let target = match fs::canonicalize(path) {
        Ok(target) => target,
        Err(_) => {
            return match fs::symlink_metadata(path) {
                // 無いパスは新しいファイルとして作る。
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    write_via_temp(path, contents, None)
                }
                // リンク先の無いシンボリックリンクなどは直接書く。
                _ => fs::write(path, contents),
            };
        }
    };
    let metadata = match fs::metadata(&target) {
        Ok(metadata) => metadata,
        Err(_) => return fs::write(path, contents),
    };
    // デバイスや FIFO を開くと止まるので、通常のファイルかを先に見る。
    if !metadata.is_file() {
        return fs::write(path, contents);
    }
    // ハードリンクを置き換えると別の名前だけが古い中身のまま残る。
    #[cfg(unix)]
    if metadata.nlink() > 1 {
        return fs::write(path, contents);
    }
    // rename は書き込み禁止のファイルも置き換えられてしまうので、先に開いて確かめる。
    OpenOptions::new().write(true).open(&target)?;
    write_via_temp(&target, contents, Some(&metadata))
}

/// 同じフォルダの一時ファイルに書いてから `target` へ置き換える。
///
/// `existing` は置き換える相手のメタデータ。新しく作るファイルなら `None`。
fn write_via_temp(
    target: &Path,
    contents: &[u8],
    existing: Option<&fs::Metadata>,
) -> io::Result<()> {
    let dir = match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let Some(file_name) = target.file_name() else {
        return fs::write(target, contents);
    };

    let mut created = None;
    for number in 0..16 {
        let mut name = OsString::from(".");
        name.push(file_name);
        name.push(format!(".{}-{number}.tmp", std::process::id()));
        let candidate = dir.join(&name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                created = Some((file, candidate));
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            // 一時ファイルを作れないフォルダでは直接書くしかない。
            Err(_) => return fs::write(target, contents),
        }
    }
    let Some((mut file, temp_path)) = created else {
        return fs::write(target, contents);
    };

    // 所有者が変わってしまうなら置き換えずに直接書く。
    #[cfg(unix)]
    if let Some(metadata) = existing {
        let same_owner = file
            .metadata()
            .is_ok_and(|temp| temp.uid() == metadata.uid() && temp.gid() == metadata.gid());
        if !same_owner {
            drop(file);
            let _ = fs::remove_file(&temp_path);
            return fs::write(target, contents);
        }
    }

    // 中身より先に写す。あとにすると、本人しか読めないファイルの中身が一瞬ほかの人にも見える。
    if let Some(metadata) = existing
        && file.set_permissions(metadata.permissions()).is_err()
    {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return fs::write(target, contents);
    }

    // ここで失敗したときに直接書くと、書きかけの内容で元を壊してしまう。
    if let Err(err) = file.write_all(contents).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }
    drop(file);

    match fs::rename(&temp_path, target) {
        Ok(()) => Ok(()),
        Err(rename_err) => match fs::write(target, contents) {
            Ok(()) => {
                let _ = fs::remove_file(&temp_path);
                Ok(())
            }
            // 直接書くのにも失敗したら、中身の揃った一時ファイルが唯一の写しなので残す。
            Err(write_err) => Err(io::Error::new(
                write_err.kind(),
                format!(
                    "failed to replace {}: {rename_err}; writing directly also failed: {write_err}; \
                     the new contents remain in {}",
                    target.display(),
                    temp_path.display()
                ),
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vink-safe-write-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<OsString> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn 新規作成する() {
        let dir = temp_dir("new");
        let path = dir.join("doc.svg");
        write(&path, b"hello").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        assert_eq!(names(&dir), [OsString::from("doc.svg")]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn 上書きして一時ファイルを残さない() {
        let dir = temp_dir("overwrite");
        let path = dir.join("doc.svg");
        fs::write(&path, b"old").unwrap();
        write(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(names(&dir), [OsString::from("doc.svg")]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn 元のファイルを書き換えずに置き換える() {
        use std::io::Read;
        let dir = temp_dir("replace");
        let path = dir.join("doc.svg");
        fs::write(&path, b"old").unwrap();
        // 直接上書きする実装なら、先に開いたほうからも新しい中身が見えてしまう。
        let mut before = fs::File::open(&path).unwrap();
        write(&path, b"new").unwrap();
        let mut contents = Vec::new();
        before.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, b"old");
        assert_eq!(fs::read(&path).unwrap(), b"new");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn 無いフォルダへはエラー() {
        let dir = temp_dir("missing");
        let err = write(&dir.join("missing").join("doc.svg"), b"x").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn パーミッションを引き継ぐ() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("mode");
        let path = dir.join("doc.svg");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        write(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        assert_eq!(names(&dir), [OsString::from("doc.svg")]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn シンボリックリンクは残してリンク先を置き換える() {
        use std::os::unix::fs::symlink;
        let dir = temp_dir("symlink");
        let target = dir.join("real.svg");
        let link = dir.join("link.svg");
        fs::write(&target, b"old").unwrap();
        symlink("real.svg", &link).unwrap();

        write(&link, b"new").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("real.svg"));
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(
            names(&dir),
            [OsString::from("link.svg"), OsString::from("real.svg")]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn ハードリンクは両方の名前から新しい中身が見える() {
        let dir = temp_dir("hardlink");
        let a = dir.join("a.svg");
        let b = dir.join("b.svg");
        fs::write(&a, b"old").unwrap();
        fs::hard_link(&a, &b).unwrap();

        write(&a, b"new").unwrap();
        assert_eq!(fs::read(&a).unwrap(), b"new");
        assert_eq!(fs::read(&b).unwrap(), b"new");
        assert_eq!(
            names(&dir),
            [OsString::from("a.svg"), OsString::from("b.svg")]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn リンク先の無いシンボリックリンクに書く() {
        use std::os::unix::fs::symlink;
        let dir = temp_dir("dangling");
        let target = dir.join("real.svg");
        let link = dir.join("link.svg");
        symlink("real.svg", &link).unwrap();

        write(&link, b"new").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(
            names(&dir),
            [OsString::from("link.svg"), OsString::from("real.svg")]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn 書き込み禁止のファイルはエラーで中身が変わらない() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("readonly-file");
        let path = dir.join("doc.svg");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        // root では書き込み禁止が効かないので、効いているか確かめてから判定する。
        if OpenOptions::new().write(true).open(&path).is_ok() {
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o644));
            let _ = fs::remove_dir_all(&dir);
            return;
        }

        assert!(write(&path, b"new").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(names(&dir), [OsString::from("doc.svg")]);
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o644));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn 書き込めないフォルダの書けるファイルは保存できる() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("readonly-dir");
        let sub = dir.join("sub");
        fs::create_dir(&sub).unwrap();
        let path = sub.join("doc.svg");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
        // root では制限が効かないので、効いているか確かめてから判定する。
        if fs::write(sub.join("probe"), b"").is_ok() {
            let _ = fs::remove_file(sub.join("probe"));
            let _ = fs::set_permissions(&sub, fs::Permissions::from_mode(0o755));
            let _ = fs::remove_dir_all(&dir);
            return;
        }

        write(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(names(&sub), [OsString::from("doc.svg")]);
        let _ = fs::set_permissions(&sub, fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn utf8でないファイル名でも書ける() {
        use std::os::unix::ffi::OsStrExt;
        let dir = temp_dir("non-utf8");
        let name = std::ffi::OsStr::from_bytes(b"a\xff.svg");
        let path = dir.join(name);
        write(&path, b"old").unwrap();
        write(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(names(&dir), [name]);
        let _ = fs::remove_dir_all(&dir);
    }
}
