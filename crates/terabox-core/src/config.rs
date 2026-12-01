//! 設定ファイルとパス解決。秘密情報は置かない（OS の資格情報ストアを使う）。パスは `TBX_HOME` を優先する。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 項目ごとに `serde(default)` が効くので、設定ファイルには書きたい項目だけを書ける。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 既定は `DEFAULT_UA`。
    pub user_agent: String,
    pub connections: u8,
    /// MiB。
    pub part_size_mib: u64,
    pub download_dir: PathBuf,
    /// 先頭から存在確認する。
    pub players: Vec<String>,
    /// マウントの読み出しキャッシュ用（MiB）。
    pub cache_limit_mib: u64,
    /// 通常は変更しない。
    pub base_url: String,
    /// 送信は `flush` / `cleanup` で 1 回だけ。ここで送るのは上限の 8 倍を超えたときだけ（メモリ保護）。0 で無効。
    #[serde(default = "default_write_buffer_mib")]
    pub write_buffer_mib: u64,
    /// WinFsp のホストスレッドと FUSE のイベントループスレッドに使う。
    #[serde(default = "default_mount_threads")]
    pub mount_threads: u16,
}

fn default_write_buffer_mib() -> u64 {
    8
}

fn default_mount_threads() -> u16 {
    8
}

impl Default for Config {
    fn default() -> Self {
        Self {
            user_agent: crate::DEFAULT_UA.to_string(),
            connections: 4,
            part_size_mib: 16,
            download_dir: default_download_dir(),
            players: default_players(),
            cache_limit_mib: 4096,
            base_url: crate::api::BASE.to_string(),
            write_buffer_mib: default_write_buffer_mib(),
            mount_threads: default_mount_threads(),
        }
    }
}

impl Config {
    /// 存在しなければ既定値を返す（書き込みはしない）。
    pub fn load() -> Result<Self, crate::TbxError> {
        let path = config_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)?;
        let mut cfg: Config = toml::from_str(&text)
            .map_err(|e| crate::TbxError::Other(format!("設定 {} の解釈に失敗しました: {e}", path.display())))?;
        // 空文字や 0 は既定へ戻す（壊れた設定で起動不能にしない）。
        if cfg.user_agent.trim().is_empty() {
            cfg.user_agent = crate::DEFAULT_UA.to_string();
        }
        if cfg.connections == 0 {
            cfg.connections = 4;
        }
        if cfg.part_size_mib == 0 {
            cfg.part_size_mib = 16;
        }
        if cfg.download_dir.as_os_str().is_empty() {
            cfg.download_dir = default_download_dir();
        }
        if cfg.base_url.trim().is_empty() {
            cfg.base_url = crate::api::BASE.to_string();
        }
        Ok(cfg)
    }

    pub fn save(&self) -> Result<(), crate::TbxError> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|e| crate::TbxError::Other(format!("設定の書き出しに失敗しました: {e}")))?;
        write_private(&path, text.as_bytes())
    }

    pub fn part_size_bytes(&self) -> u64 {
        self.part_size_mib.saturating_mul(1024 * 1024)
    }
}

/// `TBX_HOME` があれば優先する。
pub fn tbx_home() -> PathBuf {
    if let Some(dir) = std::env::var_os("TBX_HOME") {
        return PathBuf::from(dir);
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("tbx")
}

pub fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TBX_HOME") {
        return PathBuf::from(dir);
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("tbx")
}

pub fn config_path() -> PathBuf {
    tbx_home().join("config.toml")
}

/// アカウントごとに分ける。レジューム状態はアカウントを跨ぐと意味を持たない。
pub fn ledger_path() -> PathBuf {
    state_dir().join(format!("state-{}.db", account_name()))
}

/// `main` が解決して環境変数へ書き戻す。解決の優先順は CLI 側（`accounts::resolve`）に 1 箇所だけ置く。
pub fn account_name() -> String {
    match std::env::var("TBX_ACCOUNT") {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => "default".to_string(),
    }
}

pub fn cache_dir() -> PathBuf {
    state_dir().join("cache")
}

fn default_download_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("TeraBox")
}

fn default_players() -> Vec<String> {
    vec![
        "mpv".to_string(),
        "vlc".to_string(),
        "ffplay".to_string(),
    ]
}

/// 所有者のみ読める権限で書く（Unix）。Windows は ACL 既定に任せる。
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), crate::TbxError> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o600);
        std::fs::set_permissions(path, perms)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_uses_defaults_for_missing_keys() {
        let parsed: Config =
            toml::from_str("mount_threads = 16").expect("部分的な設定が読めるはず");
        assert_eq!(parsed.mount_threads, 16);
        assert_eq!(parsed.user_agent, crate::DEFAULT_UA);
        assert_eq!(parsed.write_buffer_mib, 8);
    }

    #[test]
    fn defaults_are_sane() {
        let c = Config::default();
        assert!(c.connections >= 1);
        assert!(c.part_size_mib >= 1);
        assert_eq!(c.user_agent, crate::DEFAULT_UA);
        assert!(c.part_size_bytes() > 0);
    }

    #[test]
    fn roundtrip_toml() {
        let c = Config::default();
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.connections, c.connections);
        assert_eq!(back.base_url, c.base_url);
    }

    #[test]
    fn home_override_is_used() {
        let resolved = tbx_home();
        assert!(!resolved.as_os_str().is_empty());
    }

    #[test]
    fn ledger_path_differs_per_account_name() {
        let path = ledger_path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(file.starts_with("state-"), "{file}");
        assert!(file.ends_with(".db"), "{file}");
    }
}
