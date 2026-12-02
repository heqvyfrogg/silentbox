//! 暗号化された VFS。`RemoteFs` を包み、パスと内容を透過的に暗号化する。
//! 復号できない名前は一覧から落とす（平文の名前を露出させない）。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use terabox_core::crypt::Cipher;
use terabox_core::models::FsEntry;
use terabox_core::vfs::{normalize_path, parent_path, RemoteFs, RemoteMeta};
use terabox_core::TbxError;

/// 暗号ヘッダのキャッシュ有効期間。ヘッダは作成後不変。
const HEADER_TTL: Duration = Duration::from_secs(10 * 60);

/// 平文パスごとの暗号ヘッダ。
struct HeaderEntry {
    header: Vec<u8>,
    /// キャッシュした時点の暗号文サイズ。変われば作り直しとみなす。
    sealed_size: u64,
    fetched: Instant,
}

/// 暗号化層。
pub struct CryptFs {
    inner: Arc<dyn RemoteFs + Send + Sync>,
    cipher: Arc<Cipher>,
    /// 暗号ヘッダのキャッシュ（平文パス -> ヘッダ）。
    headers: Mutex<HashMap<String, HeaderEntry>>,
}

impl CryptFs {
    /// 既存の `RemoteFs` を包む。
    pub fn new(inner: Arc<dyn RemoteFs + Send + Sync>, cipher: Cipher) -> Self {
        Self {
            inner,
            cipher: Arc::new(cipher),
            headers: Mutex::new(HashMap::new()),
        }
    }

    /// 暗号ヘッダを取得する（キャッシュ経由）。
    /// `inner_size` が変わるとキャッシュを捨てる。
    async fn header_for(
        &self,
        remote: &str,
        plain: &str,
        inner_size: u64,
    ) -> Result<Vec<u8>, TbxError> {
        {
            let cache = self.headers.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = cache.get(plain) {
                if hit.fetched.elapsed() < HEADER_TTL && hit.sealed_size == inner_size {
                    return Ok(hit.header.clone());
                }
            }
        }
        let header = self
            .inner
            .read_range(remote, 0, terabox_core::crypt::HEADER_SIZE as u64)
            .await?;
        {
            let mut cache = self.headers.lock().unwrap_or_else(|e| e.into_inner());
            cache.insert(
                plain.to_string(),
                HeaderEntry {
                    header: header.clone(),
                    sealed_size: inner_size,
                    fetched: Instant::now(),
                },
            );
        }
        Ok(header)
    }

    /// ヘッダのキャッシュを捨てる（復号の認証に失敗したとき）。
    fn forget_header(&self, plain: &str) {
        let mut cache = self.headers.lock().unwrap_or_else(|e| e.into_inner());
        cache.remove(plain);
    }

    /// 平文パスを暗号化パスへ。`is_dir` で最後のセグメントの扱いが変わる。
    pub fn to_remote(&self, plain: &str, is_dir: bool) -> String {
        let normalized = normalize_path(plain);
        if normalized == "/" {
            return "/".to_string();
        }
        let trimmed = normalized.trim_start_matches('/');
        let encrypted = self.cipher.encrypt_path(trimmed, is_dir);
        format!("/{encrypted}")
    }

    /// 暗号化パスを平文パスへ。
    pub fn to_plain(&self, remote: &str, is_dir: bool) -> Result<String, TbxError> {
        let normalized = normalize_path(remote);
        if normalized == "/" {
            return Ok("/".to_string());
        }
        let trimmed = normalized.trim_start_matches('/');
        let plain = self.cipher.decrypt_path(trimmed, is_dir)?;
        Ok(format!("/{plain}"))
    }
}

/// 復号後のサイズを返す。暗号化されていないファイルはそのままのサイズ。
fn decrypted_size(cipher: &Cipher, size: u64) -> u64 {
    cipher.decrypted_size(size).unwrap_or(size)
}

#[async_trait::async_trait]
impl RemoteFs for CryptFs {
    async fn read_dir(&self, path: &str) -> Result<Vec<FsEntry>, TbxError> {
        let remote = self.to_remote(path, true);
        let entries = self.inner.read_dir(&remote).await?;

        let mut out = Vec::with_capacity(entries.len());
        let mut skipped = 0usize;
        for mut entry in entries {
            let plain = match self.to_plain(&entry.path, entry.isdir) {
                Ok(p) => p,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            // 平文名に戻して上位へ渡す。
            entry.server_filename = plain
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string();
            entry.path = plain;
            if !entry.isdir {
                entry.size = decrypted_size(&self.cipher, entry.size);
            }
            out.push(entry);
        }
        if skipped > 0 {
            eprintln!(
                "[crypt] {} は復号できない名前の項目を {} 件除外しました（平文か別の鍵で作られたものです）",
                path, skipped
            );
        }
        Ok(out)
    }

    async fn metadata(&self, path: &str) -> Result<Option<RemoteMeta>, TbxError> {
        // ファイルかディレクトリか分からないので、両方の名前で照会する。
        for is_dir in [false, true] {
            let remote = self.to_remote(path, is_dir);
            if let Some(meta) = self.inner.metadata(&remote).await? {
                let mut meta = meta;
                meta.path = path.to_string();
                if !meta.is_dir {
                    meta.size = decrypted_size(&self.cipher, meta.size);
                }
                return Ok(Some(meta));
            }
        }
        Ok(None)
    }

    async fn read(&self, path: &str) -> Result<Vec<u8>, TbxError> {
        let remote = self.to_remote(path, false);
        let sealed = self.inner.read(&remote).await?;
        self.cipher.decrypt_data(&sealed)
    }

    async fn read_range(&self, path: &str, offset: u64, length: u64) -> Result<Vec<u8>, TbxError> {
        if length == 0 {
            return Ok(Vec::new());
        }
        let remote = self.to_remote(path, false);

        // 暗号文のサイズは内側のメタ情報から取る（ヘッダキャッシュの判定用）。
        let inner_size = self.inner.metadata(&remote).await?.map(|m| m.size).unwrap_or(0);

        // ヘッダは 1 回だけ取ってキャッシュする（ファイル作成後は不変）。
        let mut header = self.header_for(&remote, path, inner_size).await?;

        let (start, end) = self.cipher.range_plan(offset, length);
        let want = end.saturating_sub(start);
        let mut body = self.inner.read_range(&remote, start, want).await?;

        match self
            .cipher
            .decrypt_range_from(offset, length, &header, &body)
        {
            Ok(data) => Ok(data),
            Err(first_error) => {
                // ヘッダが古い可能性がある。1 回だけ取り直して再試行する。
                self.forget_header(path);
                header = self
                    .inner
                    .read_range(&remote, 0, terabox_core::crypt::HEADER_SIZE as u64)
                    .await?;
                body = self.inner.read_range(&remote, start, want).await?;
                self.cipher
                    .decrypt_range_from(offset, length, &header, &body)
                    .map_err(|_| first_error)
            }
        }
    }

    async fn write(&self, path: &str, data: &[u8]) -> Result<(), TbxError> {
        let remote = self.to_remote(path, false);
        let sealed = self.cipher.encrypt_data(data);
        // 作り直すと nonce が変わる。古いヘッダを握り続けないよう捨てる。
        self.forget_header(path);
        self.inner.write(&remote, &sealed).await
    }

    async fn delete(&self, path: &str) -> Result<(), TbxError> {
        self.forget_header(path);
        // ファイル名とディレクトリ名の両方を試す。
        let mut last_error = None;
        for is_dir in [false, true] {
            let remote = self.to_remote(path, is_dir);
            match self.inner.delete(&remote).await {
                Ok(()) => return Ok(()),
                Err(e) => last_error = Some(e),
            }
        }
        Err(last_error.unwrap_or_else(|| {
            TbxError::Other(format!("{path} を削除できませんでした"))
        }))
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), TbxError> {
        self.forget_header(from);
        self.forget_header(to);
        // ディレクトリかファイルか分からないので、両方の組み合わせを試す。
        let mut last_error = None;
        for is_dir in [false, true] {
            let from_remote = self.to_remote(from, is_dir);
            let to_remote = self.to_remote(to, is_dir);
            match self.inner.rename(&from_remote, &to_remote).await {
                Ok(()) => return Ok(()),
                Err(e) => last_error = Some(e),
            }
        }
        Err(last_error.unwrap_or_else(|| {
            TbxError::Other(format!("{from} を {to} へ改名できませんでした"))
        }))
    }

    async fn create_dir(&self, path: &str) -> Result<(), TbxError> {
        let remote = self.to_remote(path, true);
        self.inner.create_dir(&remote).await
    }
}

/// 親ディレクトリのパスを平文で返す（マウント側の助け）。
pub fn plain_parent(path: &str) -> String {
    parent_path(&normalize_path(path))
}

