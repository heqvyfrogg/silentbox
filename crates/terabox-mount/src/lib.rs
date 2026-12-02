//! TeraBox のマウント実装。WinFsp / FUSE / WebDAV が共通の `RemoteFs` を経由する。

pub mod remote;
pub mod runtime;
pub mod teraboxfs;
pub mod webdav;
pub mod winname;

#[cfg(all(unix, feature = "fuse-backend"))]
pub mod fuse_fs;

#[cfg(feature = "crypt")]
pub mod cryptfs;

#[cfg(any(all(unix, feature = "fuse-backend"), feature = "crypt"))]
use std::sync::Arc;

use terabox_core::Session;

pub fn winfsp_available() -> bool {
    #[cfg(windows)]
    {
        winfsp_dll_candidates().iter().any(|p| p.exists())
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
pub fn winfsp_dll_candidates() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;

    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("winfsp-x64.dll"));
        }
    }

    for subkey in [
        r"SOFTWARE\WOW6432Node\WinFsp",
        r"SOFTWARE\WinFsp",
    ] {
        if let Some(dir) = read_install_dir(subkey) {
            candidates.push(PathBuf::from(dir).join("bin").join("winfsp-x64.dll"));
        }
    }

    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(pf) = std::env::var(var) {
            candidates.push(PathBuf::from(pf).join(r"WinFsp\bin\winfsp-x64.dll"));
        }
    }

    candidates
}

/// 解決済みの DLL を絶対パスで先読みし、読み込んだパスを返す。
#[cfg(all(windows, feature = "winfsp-backend"))]
pub fn preload_winfsp_dll() -> Option<std::path::PathBuf> {
    use std::sync::OnceLock;

    static LOADED: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    LOADED
        .get_or_init(|| {
            for candidate in winfsp_dll_candidates() {
                if !candidate.exists() {
                    continue;
                }
                // プロセス終了まで保持する（落とすと遅延ロードが失敗する）。
                match unsafe { libloading::Library::new(&candidate) } {
                    Ok(lib) => {
                        std::mem::forget(lib);
                        return Some(candidate);
                    }
                    Err(_) => continue,
                }
            }
            None
        })
        .clone()
}

#[cfg(windows)]
fn read_install_dir(subkey: &str) -> Option<String> {
    let output = std::process::Command::new("reg")
        .args(["query", &format!(r"HKLM\{subkey}"), "/v", "InstallDir"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .find(|l| l.contains("InstallDir"))
        .and_then(|l| l.split("REG_SZ").nth(1))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn fuse_available() -> bool {
    #[cfg(all(unix, feature = "fuse-backend"))]
    {
        std::path::Path::new("/dev/fuse").exists()
    }
    #[cfg(not(all(unix, feature = "fuse-backend")))]
    {
        false
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MountTuning {
/// 書き込みを溜めてから送る閾値（バイト）。0 なら毎回送る。
    pub write_buffer: usize,
    pub threads: usize,
    pub part_size: u64,
}

impl Default for MountTuning {
    fn default() -> Self {
        Self {
            write_buffer: 8 * 1024 * 1024,
            threads: 8,
            part_size: 4 * 1024 * 1024,
        }
    }
}

pub async fn mount_winfsp(session: Session, drive: &str) -> anyhow::Result<()> {
    mount_winfsp_tuned(session, drive, MountTuning::default()).await
}

pub async fn mount_winfsp_tuned(
    session: Session,
    drive: &str,
    tuning: MountTuning,
) -> anyhow::Result<()> {
    if !winfsp_available() {
        anyhow::bail!(
            "WinFsp がインストールされていません。`tbx mount {drive} --mode webdav` を使うか、https://winfsp.dev/ から WinFsp を導入してください。"
        );
    }

    #[cfg(all(windows, feature = "winfsp-backend"))]
    {
        let _ = &tuning;
        teraboxfs::mount_with_winfsp_tuned(session, drive, tuning).await
    }
    #[cfg(not(all(windows, feature = "winfsp-backend")))]
    {
        let _ = (session, drive, tuning);
        anyhow::bail!(
            "このビルドは WinFsp バックエンドを含んでいません。`--features winfsp-backend` と MSVC ターゲットでビルドしてください。`tbx mount {drive} --mode webdav` も使えます。"
        )
    }
}

pub async fn mount_fuse(session: Session, mountpoint: &str) -> anyhow::Result<()> {
    mount_fuse_tuned(session, mountpoint, MountTuning::default()).await
}

pub async fn mount_fuse_tuned(
    session: Session,
    mountpoint: &str,
    tuning: MountTuning,
) -> anyhow::Result<()> {
    #[cfg(all(unix, feature = "fuse-backend"))]
    {
        let api = terabox_core::api::ApiClient::new(session.clone())?;
        let fs = Arc::new(remote::TeraBoxFs::with_part_size(
            api,
            session,
            tuning.part_size,
        ));
        let usage_source = Arc::clone(&fs);
        let usage: Arc<dyn Fn() -> Option<(u64, u64)> + Send + Sync> = Arc::new(move || {
            let remote_api = Arc::clone(&usage_source);
            crate::runtime::block_on(async move { remote_api.usage().await })
                .map(|u| (u.total, u.free))
        });
        fuse_fs::mount(
            fs,
            std::path::Path::new(mountpoint),
            Some(usage),
            tuning.threads,
        )
        .await
    }
    #[cfg(not(all(unix, feature = "fuse-backend")))]
    {
        let _ = (session, mountpoint, tuning);
        anyhow::bail!(
            "このビルドは FUSE バックエンドを含んでいません。`--features fuse-backend` でビルドしてください。`tbx mount {mountpoint} --mode webdav` も使えます。"
        )
    }
}

pub async fn mount_webdav(session: Session, drive: &str, port: u16) -> anyhow::Result<()> {
    webdav::serve_and_connect(session, drive, port).await
}

/// 暗号化の可否を判定する材料。秘密（パスワード）はここに含めない。
#[cfg(feature = "crypt")]
pub struct CryptSetup {
    pub cipher: terabox_core::crypt::Cipher,
}

#[cfg(feature = "crypt")]
impl std::fmt::Debug for CryptSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CryptSetup").finish_non_exhaustive()
    }
}

#[cfg(feature = "crypt")]
pub fn encrypt_fs(
    session: Session,
    cipher: terabox_core::crypt::Cipher,
    part_size: u64,
) -> anyhow::Result<Arc<dyn terabox_core::vfs::RemoteFs + Send + Sync>> {
    let api = terabox_core::api::ApiClient::new(session.clone())?;
    let inner = Arc::new(remote::TeraBoxFs::with_part_size(api, session, part_size))
        as Arc<dyn terabox_core::vfs::RemoteFs + Send + Sync>;
    Ok(Arc::new(cryptfs::CryptFs::new(inner, cipher)))
}

/// 暗号化して WinFsp でマウントする。容量は平文側から取る。
#[cfg(feature = "crypt")]
pub async fn mount_winfsp_encrypted(
    session: Session,
    drive: &str,
    cipher: terabox_core::crypt::Cipher,
    tuning: MountTuning,
) -> anyhow::Result<()> {
    if !winfsp_available() {
        anyhow::bail!(
            "WinFsp がインストールされていません。`--mode webdav` を使うか、https://winfsp.dev/ から WinFsp を導入してください。"
        );
    }

    #[cfg(all(windows, feature = "winfsp-backend"))]
    {
        let api = terabox_core::api::ApiClient::new(session.clone())?;
        let plain = Arc::new(remote::TeraBoxFs::with_part_size(
            api,
            session,
            tuning.part_size,
        ));

        let usage_source = Arc::clone(&plain);
        let usage: Arc<dyn Fn() -> Option<(u64, u64)> + Send + Sync> = Arc::new(move || {
            let remote = Arc::clone(&usage_source);
            crate::runtime::block_on(async move { remote.usage().await }).map(|u| (u.total, u.free))
        });

        let encrypted = cryptfs::CryptFs::new(
            plain as Arc<dyn terabox_core::vfs::RemoteFs + Send + Sync>,
            cipher,
        );
        teraboxfs::mount_with_fs(Arc::new(encrypted), drive, Some(usage), tuning.write_buffer, tuning.threads).await
    }
    #[cfg(not(all(windows, feature = "winfsp-backend")))]
    {
        let _ = (session, drive, cipher, tuning);
        anyhow::bail!("このビルドは WinFsp バックエンドを含んでいません。");
    }
}

#[cfg(feature = "crypt")]
pub async fn mount_fuse_encrypted(
    session: Session,
    mountpoint: &str,
    cipher: terabox_core::crypt::Cipher,
    tuning: MountTuning,
) -> anyhow::Result<()> {
    #[cfg(all(unix, feature = "fuse-backend"))]
    {
        let fs = encrypt_fs(session, cipher, tuning.part_size)?;
        fuse_fs::mount(
            fs,
            std::path::Path::new(mountpoint),
            None,
            tuning.threads,
        )
        .await
    }
    #[cfg(not(all(unix, feature = "fuse-backend")))]
    {
        let _ = (session, mountpoint, cipher, tuning);
        anyhow::bail!("このビルドは FUSE バックエンドを含んでいません。");
    }
}

#[cfg(feature = "crypt")]
pub async fn mount_webdav_encrypted(
    session: Session,
    drive: &str,
    port: u16,
    cipher: terabox_core::crypt::Cipher,
    tuning: MountTuning,
) -> anyhow::Result<()> {
    let fs = encrypt_fs(session, cipher, tuning.part_size)?;
    webdav::serve_fs_and_connect(fs, drive, port).await
}
