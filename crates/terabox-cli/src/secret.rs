use std::path::{Path, PathBuf};

use terabox_core::Session;

const SERVICE: &str = "tbx.terabox";

const LEGACY_ACCOUNT: &str = "session";

/// musl では D-Bus を静的リンクできないため、このビルドは資格情報ストアを含まない。
pub const HAS_KEYRING: bool =
    cfg!(any(target_os = "windows", target_os = "macos", target_env = "gnu"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorePreference {
    Auto,
    Keyring,
    File,
}

impl StorePreference {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim() {
            "auto" => Ok(Self::Auto),
            "keyring" => Ok(Self::Keyring),
            "file" => Ok(Self::File),
            other => Err(format!(
                "保存先は auto / keyring / file のいずれかを指定してください（受け取った値: {other}）"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreKind {
    Keyring,
    File,
}

impl StoreKind {
    #[allow(dead_code)]
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "keyring" => Ok(Self::Keyring),
            "file" => Ok(Self::File),
            other => Err(format!(
                "保存先は keyring か file を指定してください（受け取った値: {other}）"
            )),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Keyring => "keyring",
            Self::File => "file",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveOutcome {
    pub kind: StoreKind,
    pub fell_back: bool,
    pub fallback_reason: Option<String>,
}

#[derive(Debug)]
pub enum StoreError {
    Unavailable(String),
    Failed(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(m) => write!(f, "保存先が使えません: {m}"),
            Self::Failed(m) => write!(f, "保存に失敗しました: {m}"),
        }
    }
}

pub fn keyring_availability_issue() -> Option<String> {
    if !HAS_KEYRING {
        return Some("このビルドは OS 資格情報ストアを含みません（musl ビルドなど）".into());
    }
    #[cfg(all(unix, not(target_os = "macos"), target_env = "gnu"))]
    {
        let dbus = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok();
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR").ok();
        let has_runtime_bus = runtime_dir
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .map(|dir| Path::new(dir).join("bus").exists())
            .unwrap_or(false);
        return linux_dbus_issue(dbus.as_deref(), has_runtime_bus);
    }
    #[cfg(not(all(unix, not(target_os = "macos"), target_env = "gnu")))]
    {
        None
    }
}

#[allow(dead_code)]
pub fn linux_dbus_issue(dbus_addr: Option<&str>, has_runtime_bus: bool) -> Option<String> {
    let has_env = dbus_addr.map(|v| !v.trim().is_empty()).unwrap_or(false);
    if has_env || has_runtime_bus {
        None
    } else {
        Some(
            "D-Bus セッションバス（DBUS_SESSION_BUS_ADDRESS）が見つからないため Secret Service を利用できません"
                .into(),
        )
    }
}

pub fn secret_dir(home: &Path) -> PathBuf {
    home.join("secrets")
}

pub fn secret_file(home: &Path, account: &str) -> PathBuf {
    secret_dir(home).join(format!("{account}.json"))
}

pub fn save(
    home: &Path,
    account: &str,
    kind: StoreKind,
    session: &Session,
) -> Result<(), StoreError> {
    let payload = serde_json::to_string(session)
        .map_err(|e| StoreError::Failed(format!("セッションを直列化できません: {e}")))?;
    match kind {
        StoreKind::Keyring => keyring_save(account, &payload),
        StoreKind::File => write_secret_file(home, account, &payload),
    }
}

pub fn save_with_preference(
    home: &Path,
    account: &str,
    pref: StorePreference,
    session: &Session,
) -> Result<SaveOutcome, StoreError> {
    save_with_preference_inner(home, account, pref, session, keyring_availability_issue())
}

fn save_with_preference_inner(
    home: &Path,
    account: &str,
    pref: StorePreference,
    session: &Session,
    precheck_issue: Option<String>,
) -> Result<SaveOutcome, StoreError> {
    match pref {
        StorePreference::File => {
            save(home, account, StoreKind::File, session)?;
            Ok(SaveOutcome {
                kind: StoreKind::File,
                fell_back: false,
                fallback_reason: None,
            })
        }
        StorePreference::Keyring => {
            if let Some(reason) = precheck_issue {
                return Err(StoreError::Unavailable(format!(
                    "{reason}。`--store file` または環境変数 `TBX_STORE=file` を指定してください。"
                )));
            }
            save(home, account, StoreKind::Keyring, session).map_err(|e| match e {
                StoreError::Unavailable(m) => StoreError::Unavailable(format!(
                    "{m}。`--store file` または環境変数 `TBX_STORE=file` を指定してください。"
                )),
                other => other,
            })?;
            Ok(SaveOutcome {
                kind: StoreKind::Keyring,
                fell_back: false,
                fallback_reason: None,
            })
        }
        StorePreference::Auto => {
            if let Some(reason) = precheck_issue {
                save(home, account, StoreKind::File, session)?;
                return Ok(SaveOutcome {
                    kind: StoreKind::File,
                    fell_back: true,
                    fallback_reason: Some(reason),
                });
            }
            match save(home, account, StoreKind::Keyring, session) {
                Ok(()) => Ok(SaveOutcome {
                    kind: StoreKind::Keyring,
                    fell_back: false,
                    fallback_reason: None,
                }),
                Err(StoreError::Unavailable(reason)) => {
                    save(home, account, StoreKind::File, session)?;
                    Ok(SaveOutcome {
                        kind: StoreKind::File,
                        fell_back: true,
                        fallback_reason: Some(reason),
                    })
                }
                Err(other) => Err(other),
            }
        }
    }
}

pub fn load(home: &Path, account: &str, kind: StoreKind) -> Result<Option<Session>, String> {
    let payload: Option<String> = match kind {
        StoreKind::Keyring => keyring_load(account)?,
        StoreKind::File => {
            let path = secret_file(home, account);
            if !path.exists() {
                return Ok(None);
            }
            Some(read_secret_file(&path)?)
        }
    };
    let Some(payload) = payload else {
        return Ok(None);
    };
    let session: Session = serde_json::from_str(&payload)
        .map_err(|e| format!("保存されたセッションを読めません: {e}"))?;
    Ok(Some(session))
}

pub fn detect_kind(home: &Path, account: &str) -> StoreKind {
    if secret_file(home, account).exists() {
        return StoreKind::File;
    }
    if matches!(
        std::env::var("TBX_STORE").ok().as_deref().map(str::trim),
        Some("file")
    ) {
        return StoreKind::File;
    }
    if keyring_availability_issue().is_some() {
        return StoreKind::File;
    }
    StoreKind::Keyring
}

pub fn delete(home: &Path, account: &str, kind: StoreKind) -> Result<bool, String> {
    match kind {
        StoreKind::Keyring => keyring_delete(account),
        StoreKind::File => {
            let path = secret_file(home, account);
            if !path.exists() {
                return Ok(false);
            }
            std::fs::remove_file(&path)
                .map_err(|e| format!("{} を消せません: {e}", path.display()))?;
            Ok(true)
        }
    }
}

pub fn has_legacy() -> bool {
    if keyring_availability_issue().is_some() {
        return false;
    }
    matches!(keyring_load_raw(LEGACY_ACCOUNT), Ok(Some(_)))
}

pub fn load_legacy() -> Result<Option<Session>, String> {
    let Some(payload) = keyring_load_raw(LEGACY_ACCOUNT)? else {
        return Ok(None);
    };
    let session: Session =
        serde_json::from_str(&payload).map_err(|e| format!("旧セッションを読めません: {e}"))?;
    Ok(Some(session))
}

pub fn delete_legacy() -> Result<(), String> {
    keyring_delete_raw(LEGACY_ACCOUNT).map(|_| ())
}

/// 旧版はアカウント名を接頭辞なしで保存していた。読むときだけ接頭辞を付けない。
#[cfg(any(target_os = "windows", target_os = "macos", target_env = "gnu"))]
fn keyring_load_raw(account: &str) -> Result<Option<String>, String> {
    let entry = keyring::Entry::new(SERVICE, account)
        .map_err(|e| format!("資格情報ストアを開けません: {e}"))?;
    match entry.get_password() {
        Ok(text) => Ok(Some(text)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("資格情報ストアから読めません: {e}")),
    }
}

#[cfg(any(target_os = "windows", target_os = "macos", target_env = "gnu"))]
fn keyring_delete_raw(account: &str) -> Result<bool, String> {
    let entry = keyring::Entry::new(SERVICE, account)
        .map_err(|e| format!("資格情報ストアを開けません: {e}"))?;
    match entry.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(format!("削除できませんでした: {e}")),
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_env = "gnu")))]
fn keyring_load_raw(_account: &str) -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_env = "gnu")))]
fn keyring_delete_raw(_account: &str) -> Result<bool, String> {
    Ok(false)
}

#[cfg(any(target_os = "windows", target_os = "macos", target_env = "gnu"))]
fn keyring_save(account: &str, payload: &str) -> Result<(), StoreError> {
    let entry = keyring::Entry::new(SERVICE, &format!("account:{account}"))
        .map_err(|e| StoreError::Unavailable(format!("資格情報ストアを開けません: {e}")))?;
    entry
        .set_password(payload)
        .map_err(|e| StoreError::Unavailable(format!("資格情報ストアへ書けません: {e}")))
}

#[cfg(any(target_os = "windows", target_os = "macos", target_env = "gnu"))]
fn keyring_load(account: &str) -> Result<Option<String>, String> {
    let entry = keyring::Entry::new(SERVICE, &format!("account:{account}"))
        .map_err(|e| format!("資格情報ストアを開けません: {e}"))?;
    match entry.get_password() {
        Ok(text) => Ok(Some(text)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("資格情報ストアから読めません: {e}")),
    }
}

#[cfg(any(target_os = "windows", target_os = "macos", target_env = "gnu"))]
fn keyring_delete(account: &str) -> Result<bool, String> {
    let entry = keyring::Entry::new(SERVICE, &format!("account:{account}"))
        .map_err(|e| format!("資格情報ストアを開けません: {e}"))?;
    match entry.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(format!("削除できませんでした: {e}")),
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_env = "gnu")))]
fn keyring_save(_account: &str, _payload: &str) -> Result<(), StoreError> {
    Err(StoreError::Unavailable(
        "このビルドは資格情報ストアを含みません。`--store file` を指定してください。".to_string(),
    ))
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_env = "gnu")))]
fn keyring_load(_account: &str) -> Result<Option<String>, String> {
    Err("このビルドは資格情報ストアを含みません。`--store file` を指定してください。".to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_env = "gnu")))]
fn keyring_delete(_account: &str) -> Result<bool, String> {
    Err("このビルドは資格情報ストアを含みません。`--store file` を指定してください。".to_string())
}

/// secrets/ を 0700 にし、作成時点から 0600 の一時ファイルへ書いて rename する（権限露出と中途 JSON を防ぐ）。
fn write_secret_file(home: &Path, account: &str, payload: &str) -> Result<(), StoreError> {
    use std::io::Write;

    let dir = secret_dir(home);
    std::fs::create_dir_all(&dir)
        .map_err(|e| StoreError::Failed(format!("{} を作れません: {e}", dir.display())))?;
    restrict_dir_permissions(&dir)
        .map_err(|e| StoreError::Failed(format!("{} の権限を絞れません: {e}", dir.display())))?;

    let path = secret_file(home, account);
    let tmp = dir.join(format!(".{account}.json.tmp.{}", std::process::id()));

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts
        .open(&tmp)
        .map_err(|e| StoreError::Failed(format!("{} を開けません: {e}", tmp.display())))?;
    file.write_all(payload.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            StoreError::Failed(format!("{} へ書けません: {e}", tmp.display()))
        })?;
    drop(file);

    restrict_permissions(&tmp)
        .map_err(|e| StoreError::Failed(format!("{} の権限を絞れません: {e}", tmp.display())))?;

    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        StoreError::Failed(format!("{} へ配置できません: {e}", path.display()))
    })
}

fn restrict_dir_permissions(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o700);
        std::fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn restrict_permissions(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o600);
        std::fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn read_secret_file(path: &Path) -> Result<String, String> {
    check_permissions(path)?;
    std::fs::read_to_string(path).map_err(|e| format!("{} を読めません: {e}", path.display()))
}

pub fn check_permissions(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .map_err(|e| format!("{} の権限を読めません: {e}", path.display()))?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(format!(
                "{} の権限が緩すぎます（{:o}）。`chmod 600 {}` を実行してください。",
                path.display(),
                mode & 0o777,
                path.display()
            ));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

