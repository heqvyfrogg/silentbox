//! `RemoteFs` の TeraBox 実装。一覧とメタを短期キャッシュする。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use terabox_core::api::ApiClient;
use terabox_core::error::TbxError;
use terabox_core::models::FsEntry;
use terabox_core::session::Session;
use terabox_core::transfer::Downloader;
use terabox_core::vfs::{base_name, normalize_path, parent_path, RemoteFs, RemoteMeta};

const CACHE_TTL: Duration = Duration::from_secs(15);

const QUOTA_TTL: Duration = Duration::from_secs(30);

const DLINK_TTL: Duration = Duration::from_secs(15 * 60);

fn trace_io(kind: &str, path: &str, offset: u64, bytes: u64, micros: u128, extra: &str) {
    if std::env::var_os("TBX_TRACE_IO").is_none() {
        return;
    }
    eprintln!(
        "[io] {kind} {path} offset={offset} bytes={bytes} micros={micros} {extra}"
    );
}

struct DlinkEntry {
    dlink: String,
    size: u64,
    fetched: Instant,
}

struct CacheEntry {
    entries: Vec<FsEntry>,
    fetched: Instant,
}

#[derive(Debug, Clone, Copy)]
pub struct VolumeUsage {
    pub total: u64,
    pub free: u64,
}

pub struct TeraBoxFs {
    api: ApiClient,
    cache: Mutex<HashMap<String, CacheEntry>>,
    quota: Mutex<Option<(VolumeUsage, Instant)>>,
    dlinks: Mutex<HashMap<String, DlinkEntry>>,
    downloader: Downloader,
    part_size: u64,
}

impl TeraBoxFs {
    pub fn new(api: ApiClient, session: Session) -> Self {
        Self::with_part_size(api, session, 4 * 1024 * 1024)
    }

    pub fn with_part_size(api: ApiClient, session: Session, part_size: u64) -> Self {
        let downloader = Downloader::new(&session).expect("ダウンロード用クライアントを作れませんでした");
        Self {
            api,
            cache: Mutex::new(HashMap::new()),
            quota: Mutex::new(None),
            dlinks: Mutex::new(HashMap::new()),
            downloader,
            part_size,
        }
    }

    async fn dlink_for(&self, path: &str, size: u64) -> Result<String, TbxError> {
        {
            let cache = self.dlinks.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = cache.get(path) {
                if hit.fetched.elapsed() < DLINK_TTL && hit.size == size {
                    trace_io("dlink", path, 0, 0, 0, "cache=hit");
                    return Ok(hit.dlink.clone());
                }
            }
        }
        let started = Instant::now();
        let dlink = self.api.dlink(path).await?;
        trace_io("dlink", path, 0, 0, started.elapsed().as_micros(), "cache=miss");
        {
            let mut cache = self.dlinks.lock().unwrap_or_else(|e| e.into_inner());
            cache.insert(
                path.to_string(),
                DlinkEntry {
                    dlink: dlink.clone(),
                    size,
                    fetched: Instant::now(),
                },
            );
        }
        Ok(dlink)
    }

    fn forget_dlink(&self, path: &str) {
        let mut cache = self.dlinks.lock().unwrap_or_else(|e| e.into_inner());
        cache.remove(path);
    }

/// サーバの容量と残量。取得できなければ `None`（推測値で埋めない）。
    pub async fn usage(&self) -> Option<VolumeUsage> {
        {
            let guard = self.quota.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((usage, at)) = &*guard {
                if at.elapsed() < QUOTA_TTL {
                    return Some(*usage);
                }
            }
        }

        let quota = match self.api.quota().await {
            Ok(q) => q,
            Err(_) => return None,
        };
        let total = quota.total_bytes?;
        let free = quota.free_bytes()?;
        if total == 0 {
            return None;
        }

        let usage = VolumeUsage { total, free };
        let mut guard = self.quota.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some((usage, Instant::now()));
        Some(usage)
    }

    pub fn invalidate_usage(&self) {
        let mut guard = self.quota.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    async fn entries(&self, dir: &str) -> Result<Vec<FsEntry>, TbxError> {
        let key = normalize_path(dir);
        {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = cache.get(&key) {
                if hit.fetched.elapsed() < CACHE_TTL {
                    return Ok(hit.entries.clone());
                }
            }
        }
        let resp = self.api.list(&key, 1, 2000, "name", false).await?;
        let entries = resp.list;
        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.insert(
                key,
                CacheEntry {
                    entries: entries.clone(),
                    fetched: Instant::now(),
                },
            );
        }
        Ok(entries)
    }

    async fn find(&self, path: &str) -> Result<Option<FsEntry>, TbxError> {
        let p = normalize_path(path);
        if p == "/" {
            return Ok(Some(FsEntry {
                fs_id: "0".to_string(),
                server_filename: String::new(),
                path: "/".to_string(),
                isdir: true,
                size: 0,
                server_mtime: 0,
                server_ctime: 0,
                md5: String::new(),
                thumbs: None,
                category: None,
            }));
        }
        let parent = parent_path(&p);
        let name = base_name(&p);
        let list = self.entries(&parent).await?;
        Ok(list.into_iter().find(|e| e.display_name() == name))
    }
}

#[async_trait]
impl RemoteFs for TeraBoxFs {
    async fn read_dir(&self, path: &str) -> Result<Vec<FsEntry>, TbxError> {
        self.entries(path).await
    }

    async fn metadata(&self, path: &str) -> Result<Option<RemoteMeta>, TbxError> {
        Ok(self.find(path).await?.as_ref().map(RemoteMeta::from_entry))
    }

    async fn read(&self, path: &str) -> Result<Vec<u8>, TbxError> {
        let meta = self
            .metadata(path)
            .await?
            .ok_or_else(|| TbxError::Other(format!("{path} が見つかりません")))?;
        if meta.is_dir {
            return Err(TbxError::Other(format!("{path} はフォルダです")));
        }
        self.read_range(path, 0, meta.size).await
    }

    async fn read_range(&self, path: &str, offset: u64, length: u64) -> Result<Vec<u8>, TbxError> {
        let meta = self
            .metadata(path)
            .await?
            .ok_or_else(|| TbxError::Other(format!("{path} が見つかりません")))?;
        if meta.is_dir {
            return Err(TbxError::Other(format!("{path} はフォルダです")));
        }

// 終端を超える要求は空を返す（dlink サーバは範囲外に HTTP 400 を返すため）。
        if offset >= meta.size {
            return Ok(Vec::new());
        }
        let want = length.min(meta.size - offset);
        if want == 0 {
            return Ok(Vec::new());
        }

        let dlink = self.dlink_for(&meta.path, meta.size).await?;
        let started = Instant::now();
        let first = self.downloader.read_range(&dlink, offset, want).await;

        match first {
            Ok(data) => {
                trace_io(
                    "range",
                    &meta.path,
                    offset,
                    data.len() as u64,
                    started.elapsed().as_micros(),
                    "",
                );
                Ok(data)
            }
            Err(e) => {
// dlink は失効し得る。403（errno -6）なら 1 回だけ取り直す。
                if matches!(&e, TbxError::Api(err) if err.errno == -6) {
                    self.forget_dlink(&meta.path);
                    let dlink = self.dlink_for(&meta.path, meta.size).await?;
                    self.downloader
                        .read_range(&dlink, offset, want)
                        .await
                        .map_err(|e| TbxError::Other(e.to_string()))
                } else {
                    Err(TbxError::Other(e.to_string()))
                }
            }
        }
    }

    async fn write(&self, path: &str, data: &[u8]) -> Result<(), TbxError> {
        let normalized = normalize_path(path);

// `/api/create` は同名を上書きせず別名で作るため、先に削除して反映を待つ。
        if self.find(&normalized).await?.is_some() {
            self.api.delete(&[normalized.clone()]).await?;
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }

        let tmp = tempfile::NamedTempFile::new()?;
        std::fs::write(tmp.path(), data)?;
        let mut uploader = terabox_core::transfer::Uploader::new(self.api.clone());
        let mut ledger = terabox_core::store::Ledger::open(&terabox_core::config::ledger_path())?;
        let req = terabox_core::transfer::UploadRequest {
            local_path: tmp.path().to_path_buf(),
            remote_dir: parent_path(&normalized),
            remote_name: Some(base_name(&normalized)),
            part_size: self.part_size,
        };
        let result = uploader
            .upload(&req, &mut ledger, |_| {})
            .await
            .map(|_| ())
            .map_err(|e| TbxError::Other(e.to_string()));
        self.invalidate(&parent_path(&normalized));
        self.invalidate_usage();
        result
    }

    async fn delete(&self, path: &str) -> Result<(), TbxError> {
        let result = self.api.delete(&[normalize_path(path)]).await.map(|_| ());
        self.invalidate(&parent_path(path));
        self.invalidate_usage();
        result
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), TbxError> {
        let from_n = normalize_path(from);
        let to_n = normalize_path(to);
        if from_n == to_n {
            return Ok(());
        }

        let from_parent = parent_path(&from_n);
        let to_parent = parent_path(&to_n);
        let to_name = base_name(&to_n);

        let result = if from_parent == to_parent {
            self.api.rename_entry(&from_n, &to_name).await.map(|_| ())
        } else {
            self.api
                .move_entry(&from_n, &to_parent, &to_name)
                .await
                .map(|_| ())
        };

        self.invalidate(&from_parent);
        self.invalidate(&to_parent);
        result.map_err(|e| TbxError::Other(e.to_string()))
    }

    async fn create_dir(&self, path: &str) -> Result<(), TbxError> {
        let normalized = normalize_path(path);
        let result = self.api.create_dir(&normalized).await.map(|_| ());
        self.invalidate(&parent_path(&normalized));
        result
    }
}

impl TeraBoxFs {
    pub fn invalidate(&self, dir: &str) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.remove(&normalize_path(dir));
    }
}
