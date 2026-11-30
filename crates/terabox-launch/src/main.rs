//! `tbx` を切り離して起動する Windows 用ランチャー。
//!
//! ## なぜ要るか
//!
//! `tbx` はコンソールアプリ（PE サブシステム = Console）である。Windows の
//! `Run` キーから直接起動すると、OS が `conhost.exe` を起こしてコンソール
//! ウィンドウを表示する。そのウィンドウを閉じると `tbx` のプロセスも終わり、
//! マウントが外れる（実測: 再起動後の自動マウントで発生）。
//!
//! このランチャーは GUI サブシステム（PE サブシステム = Windows）なので
//! コンソールを持たない。`tbx` をデタッチして起動し、自分はすぐ終了する。
//! 結果として、画面に何も出さずにバックグラウンドでマウントが動き続ける。
//!
//! ## 失敗したとき
//!
//! GUI サブシステムなので標準エラーがどこにも出ない。起動に失敗した場合は
//! `launcher.log` へ理由を書く（場所は `TBX_LAUNCHER_LOG` で上書きできる）。

// コンソールを割り当てさせない。これが無いと、このプロセス自身にも
// コンソールウィンドウが付き、元の不具合と同じ形になる。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 起動対象の実行ファイル名。
const TBX_NAME: &str = "tbx.exe";

/// 起動対象の実行ファイル名（Unix）。
#[cfg_attr(windows, allow(dead_code))]
const TBX_NAME_UNIX: &str = "tbx";

/// 失敗を記録するファイル名。
const LOG_NAME: &str = "launcher.log";

/// 起動直後の失敗を拾うために見る時間。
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
    // 引数はそのまま渡す（`mount T: --crypt` など）。
    cmd.args(std::env::args_os().skip(1));
    // コンソールが無いプロセスなので、継承する標準入出力も無い。
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS: 新しいコンソールを作らせない。
        // CREATE_NEW_PROCESS_GROUP: Ctrl+C の配送対象にしない（端末から
        // 切り離した常駐として扱う）。
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    match cmd.spawn() {
        Ok(mut child) => {
            // すぐ終わる失敗（未ログイン・資格情報なしなど）は記録に残す。
            // 数秒だけ見るのは、常駐が始まった後の失敗を拾うためではなく、
            // 「起動直後に落ちた」ことを黙って消さないため。待つのは最初の
            // 数秒だけで、マウントの寿命は握らない。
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
            // 常駐している。子の終了を待たずに抜ける（待つとマウントの寿命を
            // 握ってしまい、元の不具合と同じ形になる）。
            std::process::exit(0);
        }
        Err(e) => {
            log(&format!("{} を起動できませんでした: {e}", target.display()));
            std::process::exit(1);
        }
    }
}

/// 同じディレクトリの `tbx` を探す。無ければ `PATH` から探す。
fn locate_tbx(dir: &Path) -> Option<PathBuf> {
    let sibling = dir.join(expected_name());
    if sibling.is_file() {
        return Some(sibling);
    }
    which_in_path(expected_name())
}

/// この環境での `tbx` の実行ファイル名。
fn expected_name() -> &'static str {
    if cfg!(windows) {
        TBX_NAME
    } else {
        TBX_NAME_UNIX
    }
}

/// `PATH` から実行ファイルを探す。
///
/// `which` クレートは依存に無いため、`PATH` を自前で走査する。Windows は
/// `PATHEXT` を考慮するが、ここでは `.exe` 固定で足りる（探すのは自分自身）。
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

/// 失敗の理由を残す。
///
/// コンソールが無いので、書ける場所へ書く。書けなければ何もしない
/// （ここで失敗して別の失敗を隠さない）。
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

/// ログの出力先。
fn log_path() -> PathBuf {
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

/// ログ行の先頭に置く時刻（秒）。日付整形の依存を増やさないための最小形。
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
        // 同じフォルダに置いた実行ファイルを優先する（配布物の同梱状態）。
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
        // 明示指定が無ければ、ユーザーのローカル領域の下に置く。
        let p = log_path();
        assert!(p.ends_with(LOG_NAME), "{}", p.display());
        assert!(p.is_absolute(), "{}", p.display());
    }
}
