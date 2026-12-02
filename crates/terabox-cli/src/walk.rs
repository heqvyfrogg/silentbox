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



/// サーバは has_more を返さないため、来なければ「要求した件数だけ返ってきたか」で判定する。
#[cfg_attr(not(feature = "crypt"), allow(dead_code))]
pub fn page_may_have_more(list_len: usize, page_size: u32, has_more: Option<i64>) -> bool {
    match has_more {
        Some(v) => v != 0,
        None => list_len >= page_size as usize,
    }
}

