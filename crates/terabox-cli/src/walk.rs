//! フォルダ一括ダウンロードの走査（ネットワークに触れない）。

use terabox_core::models::FsEntry;
use terabox_core::vfs::base_name;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    pub remote_path: String,
    pub relative_dirs: Vec<String>,
    pub file_name: String,
    pub size: u64,
    pub fs_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedDir {
    pub relative_dirs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub dirs: Vec<PlannedDir>,
    pub files: Vec<PlannedFile>,
}

/// 1 ディレクトリ分の一覧から、子の計画を積む。
///
/// `dir_relative` は、走査中のディレクトリがルートから見てどこにいるか。
pub fn extend(plan: &mut Plan, dir_relative: &[String], entries: &[FsEntry]) {
    for entry in entries {
        let name = if entry.server_filename.is_empty() {
            base_name(&entry.path)
        } else {
            entry.server_filename.clone()
        };
        if name.is_empty() {
            continue;
        }
        let mut child = dir_relative.to_vec();
        child.push(name.clone());
        if entry.isdir {
            plan.dirs.push(PlannedDir {
                relative_dirs: child,
            });
        } else {
            plan.files.push(PlannedFile {
                remote_path: entry.path.clone(),
                relative_dirs: dir_relative.to_vec(),
                file_name: name,
                size: entry.size,
                fs_id: entry.fs_id.clone(),
            });
        }
    }
}

/// 親ディレクトリを先に作れるよう並べ替える。同じ深さなら名前順。
pub fn sort(plan: &mut Plan) {
    plan.dirs.sort_by(|a, b| {
        a.relative_dirs
            .len()
            .cmp(&b.relative_dirs.len())
            .then_with(|| a.relative_dirs.cmp(&b.relative_dirs))
    });
    plan.files.sort_by(|a, b| {
        a.relative_dirs
            .len()
            .cmp(&b.relative_dirs.len())
            .then_with(|| a.relative_dirs.cmp(&b.relative_dirs))
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
}


    #[test]
    fn page_may_have_more_prefers_server_hint() {
        // 明示があればそれに従う（満杯でも 0 なら打ち切り）。
        assert!(!page_may_have_more(1000, 1000, Some(0)));
        assert!(page_may_have_more(1, 1000, Some(1)));
    }


/// 一覧の 1 ページが「まだ続きがあるか」を判定する。
///
/// サーバは `/api/list` に `has_more` を返さない（実測: 5 件のフォルダでも
/// `null`）。`has_more` が来ればそれに従い、来なければ「要求した件数だけ
/// 返ってきたか」で判定する（ページが満杯なら次のページを試す）。
/// 満杯でなければ打ち切り。
///
/// 使うのは `crypt-migrate` だけ（`crypt` 機能つきのビルド）。
/// フォルダ取得は空ページが返るまで進める方針なので、ここでは使わない。
#[cfg_attr(not(feature = "crypt"), allow(dead_code))]
pub fn page_may_have_more(list_len: usize, page_size: u32, has_more: Option<i64>) -> bool {
    match has_more {
        // サーバが明示したらそれに従う（0 なら打ち切り）。
        Some(v) => v != 0,
        // 明示が無いときは「満杯のページ」を続きの兆候とみなす。
        None => list_len >= page_size as usize,
    }
}

