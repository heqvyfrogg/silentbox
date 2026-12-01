//! リモートファイルシステムの抽象。WinFsp と WebDAV はこのトレイト越しに同じ API を叩く。
//!
//! パス規約: `/` 始まり・`/` 区切り。ルートは `/`。

use async_trait::async_trait;

use crate::error::TbxError;
use crate::models::FsEntry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMeta {
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
    /// epoch 秒。不明なら 0。
    pub mtime: i64,
    pub fs_id: String,
}

impl RemoteMeta {
    pub fn from_entry(entry: &FsEntry) -> Self {
        Self {
            path: entry.path.clone(),
            size: entry.size,
            is_dir: entry.isdir,
            mtime: entry.server_mtime,
            fs_id: entry.fs_id.clone(),
        }
    }
}

/// リモート FS 操作。
#[async_trait]
pub trait RemoteFs: Send + Sync {
    async fn read_dir(&self, path: &str) -> Result<Vec<FsEntry>, TbxError>;

    /// 存在しなければ `Ok(None)`。
    async fn metadata(&self, path: &str) -> Result<Option<RemoteMeta>, TbxError>;

    async fn read(&self, path: &str) -> Result<Vec<u8>, TbxError>;

    /// `offset` から `length` バイト。
    async fn read_range(&self, path: &str, offset: u64, length: u64) -> Result<Vec<u8>, TbxError>;

    async fn write(&self, path: &str, data: &[u8]) -> Result<(), TbxError>;

    /// 既定ではゴミ箱へ移動する実装を推奨。
    async fn delete(&self, path: &str) -> Result<(), TbxError>;

    async fn rename(&self, from: &str, to: &str) -> Result<(), TbxError>;

    async fn create_dir(&self, path: &str) -> Result<(), TbxError>;
}

/// 両バックエンドが `Arc<dyn RemoteFs>` を共有するので、参照カウント越しの委譲を用意する。
#[async_trait]
impl<T: RemoteFs + ?Sized> RemoteFs for std::sync::Arc<T> {
    async fn read_dir(&self, path: &str) -> Result<Vec<FsEntry>, TbxError> {
        (**self).read_dir(path).await
    }

    async fn metadata(&self, path: &str) -> Result<Option<RemoteMeta>, TbxError> {
        (**self).metadata(path).await
    }

    async fn read(&self, path: &str) -> Result<Vec<u8>, TbxError> {
        (**self).read(path).await
    }

    async fn read_range(&self, path: &str, offset: u64, length: u64) -> Result<Vec<u8>, TbxError> {
        (**self).read_range(path, offset, length).await
    }

    async fn write(&self, path: &str, data: &[u8]) -> Result<(), TbxError> {
        (**self).write(path, data).await
    }

    async fn delete(&self, path: &str) -> Result<(), TbxError> {
        (**self).delete(path).await
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), TbxError> {
        (**self).rename(from, to).await
    }

    async fn create_dir(&self, path: &str) -> Result<(), TbxError> {
        (**self).create_dir(path).await
    }
}

/// `//` の連続を 1 本にし、末尾の `/` を落とす（ルートは `/` のまま）。
pub fn normalize_path(input: &str) -> String {
    let replaced = input.replace('\\', "/");
    let mut out = String::with_capacity(replaced.len() + 1);
    if !replaced.starts_with('/') {
        out.push('/');
    }
    let mut last_slash = false;
    for ch in replaced.chars() {
        if ch == '/' {
            if last_slash {
                continue;
            }
            last_slash = true;
            out.push('/');
        } else {
            last_slash = false;
            out.push(ch);
        }
    }
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}

/// ルートの親はルート。
pub fn parent_path(path: &str) -> String {
    let p = normalize_path(path);
    if p == "/" {
        return "/".to_string();
    }
    match p.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => p[..i].to_string(),
        None => "/".to_string(),
    }
}

/// フォルダ一括取得で階層をローカルへ再現するために使う。`root` が祖先でなければ `None`。
pub fn relative_under(root: &str, path: &str) -> Option<Vec<String>> {
    let root = normalize_path(root);
    let path = normalize_path(path);
    if root == path {
        return Some(Vec::new());
    }
    let prefix = if root == "/" {
        "/".to_string()
    } else {
        format!("{root}/")
    };
    let rest = path.strip_prefix(&prefix)?;
    if rest.is_empty() {
        return Some(Vec::new());
    }
    Some(rest.split('/').map(|s| s.to_string()).collect())
}

/// ルートは空文字。
pub fn base_name(path: &str) -> String {
    let p = normalize_path(path);
    if p == "/" {
        return String::new();
    }
    match p.rfind('/') {
        Some(i) => p[i + 1..].to_string(),
        None => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mv_target_decomposes_into_directory_and_name() {
        let to = normalize_path("/a/b/new");
        assert_eq!(parent_path(&to), "/a/b");
        assert_eq!(to.rsplit('/').next(), Some("new"));

        assert_eq!(normalize_path("/a/b/"), "/a/b");
        assert_eq!(normalize_path("/a/b/x").rsplit('/').next(), Some("x"));

        let root_child = normalize_path("/x");
        assert_eq!(parent_path(&root_child), "/");
    }
    #[test]
    fn normalize_collapses_slashes() {
        assert_eq!(normalize_path("//a///b/"), "/a/b");
        assert_eq!(normalize_path("a/b"), "/a/b");
        assert_eq!(normalize_path("/"), "/");
        assert_eq!(normalize_path(""), "/");
        assert_eq!(normalize_path("\\\\a\\b"), "/a/b");
    }

    #[test]
    fn relative_under_only_matches_descendants() {
        assert_eq!(
            relative_under("/a", "/a/b/c"),
            Some(vec!["b".to_string(), "c".to_string()])
        );
        assert_eq!(relative_under("/", "/x"), Some(vec!["x".to_string()]));
        assert_eq!(relative_under("/a", "/a"), Some(Vec::new()));
        // 兄弟や別の枝は展開しない。
        assert_eq!(relative_under("/a", "/ab"), None);
        assert_eq!(relative_under("/a", "/b/c"), None);
        assert_eq!(relative_under("/a/b", "/a"), None);
    }

    #[test]
    fn parent_and_base() {
        assert_eq!(parent_path("/a/b/c"), "/a/b");
        assert_eq!(parent_path("/a"), "/");
        assert_eq!(parent_path("/"), "/");
        assert_eq!(base_name("/a/b/c"), "c");
        assert_eq!(base_name("/"), "");
    }
}
