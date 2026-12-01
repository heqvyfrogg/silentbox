//! `tbx` を切り離して起動する Windows 用ランチャー。
//! `tbx` はコンソールアプリなので、直接起動すると閉じたときにマウントも外れる。

// ここでコンソールを割り当てると、このランチャー自身が元の不具合と同じ形になる。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TBX_NAME: &str = "tbx.exe";

/// Unix 用。Windows では未使用だが、テストと Unix ビルドが参照する。
#[cfg_attr(windows, allow(dead_code))]
const TBX_NAME_UNIX: &str = "tbx";

const LOG_NAME: &str = "launcher.log";

/// 常駐が始まった後の失敗ではなく、起動直後に落ちたことだけを拾う時間。
const EARLY_CHECK: std::time::Duration = std::time::Duration::from_secs(5);

fn main() {
    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => {
            log(&format!("実行ファイルの位置を特定できません: {e}"));
            std::process::exit(1);
        }
    };
    let dir = match exe.parent() {
        Some(p) => p.to_path_buf(),
        None => {
            log("実行ファイルの親ディレクトリを特定できません");
            std::process::exit(1);
        }
    };

    let target = locate_tbx(&dir);
    let Some(target) = target else {
        log(&format!(
            "{} が見つかりません（このランチャーと同じフォルダに置いてください）",
            expected_name()
        ));
        std::process::exit(1);
    };

    let mut cmd = Command::new(&target);
    cmd.args(std::env::args_os().skip(1));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS: 新しいコンソールを作らせない。CREATE_NEW_PROCESS_GROUP: 端末から切り離す。
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    match cmd.spawn() {
        Ok(mut child) => {
            // 起動直後の失敗（未ログインなど）を黙って消さず記録する。
            let deadline = std::time::Instant::now() + EARLY_CHECK;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) if !status.success() => {
                        log(&format!(
                            "{} が起動直後に終了しました（終了コード {}）。\
                             既にマウント済みなら正常です（`オブジェクト名は既に存在します`）。\
                             それ以外の原因は `tbx doctor` で確認してください",
                            target.display(),
                            status.code().map(|c| c.to_string()).unwrap_or_else(|| "不明".into())
                        ));
                        std::process::exit(1);
                    }
                    Ok(Some(_)) => std::process::exit(0),
                    Ok(None) => {}
                    Err(e) => {
                        log(&format!("{} の状態を確認できませんでした: {e}", target.display()));
                        std::process::exit(1);
                    }
                }
                if std::time::Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            // 常駐した子は待たない（待つとマウントの寿命を握ってしまう）。
            std::process::exit(0);
        }
        Err(e) => {
            log(&format!("{} を起動できませんでした: {e}", target.display()));
            std::process::exit(1);
        }
    }
}

/// 同梱の `tbx` を優先する（配布物は同じフォルダに置く前提）。
fn locate_tbx(dir: &Path) -> Option<PathBuf> {
    let sibling = dir.join(expected_name());
    if sibling.is_file() {
        return Some(sibling);
    }
    which_in_path(expected_name())
}

fn expected_name() -> &'static str {
    if cfg!(windows) {
        TBX_NAME
    } else {
        TBX_NAME_UNIX
    }
}

/// `PATHEXT` は見ない（探すのは自分自身の `.exe` だけ）。
fn which_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// 書けなくても握り潰す（ここで失敗して別の失敗を隠さない）。
fn log(message: &str) {
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let line = format!("{} {message}\n", timestamp());
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
}

fn log_path() -> PathBuf {
    // 書き込み権限の無い場所（Program Files 等）でも書けるよう、ユーザー領域の下へ置く。
    if let Some(explicit) = std::env::var_os("TBX_LAUNCHER_LOG") {
        return PathBuf::from(explicit);
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    #[cfg(windows)]
    {
        base.join("silentbox").join(LOG_NAME)
    }
    #[cfg(not(windows))]
    {
        base.join(".local/share/silentbox").join(LOG_NAME)
    }
}

/// 依存を増やさないため、ログ行頭の時刻は秒だけで足りる。
fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expected_name_matches_the_platform() {
        let name = expected_name();
        if cfg!(windows) {
            assert_eq!(name, "tbx.exe");
        } else {
            assert_eq!(name, "tbx");
        }
    }

    #[test]
    fn locates_the_sibling_before_path() {
        let dir = std::env::temp_dir().join("tbx-launcher-test");
        let _ = std::fs::create_dir_all(&dir);
        let name = expected_name();
        let fake = dir.join(name);
        if std::fs::write(&fake, b"x").is_ok() {
            assert_eq!(locate_tbx(&dir), Some(fake.clone()));
            let _ = std::fs::remove_file(&fake);
        }
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn log_path_is_under_a_known_directory() {
        let p = log_path();
        assert!(p.ends_with(LOG_NAME), "{}", p.display());
        assert!(p.is_absolute(), "{}", p.display());
    }
}
