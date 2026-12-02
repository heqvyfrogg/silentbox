//! PATH と既知のインストール先から実行ファイルを探す。

use std::path::{Path, PathBuf};

pub fn which(name: &str) -> Option<PathBuf> {
    if let Some(path) = look_on_path(name) {
        return Some(path);
    }
    let direct = Path::new(name);
    if is_executable(direct) {
        return Some(direct.to_path_buf());
    }
    None
}

fn look_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let has_ext = Path::new(name).extension().is_some();
    for dir in std::env::split_paths(&path_var) {
        if has_ext {
            let candidate = dir.join(name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        } else {
            #[cfg(windows)]
            {
                for ext in ["exe", "bat", "cmd"] {
                    let candidate = dir.join(format!("{name}.{ext}"));
                    if is_executable(&candidate) {
                        return Some(candidate);
                    }
                }
            }
            #[cfg(not(windows))]
            {
                let candidate = dir.join(name);
                if is_executable(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// 「実行できるファイル」か。
pub fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // 実行ビットが 1 つも立っていなければ、呼び出しても失敗する。
        return std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// `%PROGRAMFILES%` 配下の既知パスを確認する（Windows のみ意味を持つ）。
#[allow(dead_code)]
pub fn known_programs_path(relative: &str) -> Option<PathBuf> {
    for var in ["PROGRAMFILES", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Ok(base) = std::env::var(var) {
            let candidate = PathBuf::from(base).join(relative);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

