//! アカウント索引。秘密情報は持たず、名前・uk・登録時刻だけを扱う。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 索引に載る 1 件。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountEntry {
    pub name: String,
    #[serde(default)]
    pub uk: Option<String>,
    #[serde(default)]
    pub added_at: i64,
}

/// 索引ファイル全体。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Index {
    #[serde(default)]
    pub current: String,
    #[serde(default)]
    pub accounts: Vec<AccountEntry>,
}

const MAX_NAME_LEN: usize = 32;

/// 旧版が使っていた既定名。移行の受け皿として予約する。
pub const DEFAULT_NAME: &str = "default";

/// 名前を検証する。空白・制御文字・パス区切りを受けない。
///
/// 名前は資格情報マネージャの「アカウント名」とファイル名の両方に使うため、
/// ここで一度だけ厳しく弾く（後段で別々の検証を書かない）。
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("アカウント名が空です".to_string());
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(format!(
            "アカウント名が長すぎます（{MAX_NAME_LEN} 文字まで）: {name}"
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(format!(
            "アカウント名に使えない文字が含まれています（英数字・_・- のみ）: {name}"
        ));
    }
    if name == "." || name == ".." {
        return Err(format!("アカウント名として使えません: {name}"));
    }
    Ok(())
}

pub fn index_path(home: &Path) -> PathBuf {
    home.join("accounts.toml")
}

/// 索引を読む。無ければ空の索引（`current` は空）を返す。
pub fn load(home: &Path) -> Result<Index, String> {
    let path = index_path(home);
    if !path.exists() {
        return Ok(Index::default());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("{} を読めませんでした: {e}", path.display()))?;
    let mut index: Index = toml::from_str(&text)
        .map_err(|e| format!("{} の解釈に失敗しました: {e}", path.display()))?;
    // 壊れた名前が混じっていても起動は止めないが、索引からは落とす。
    index.accounts.retain(|a| validate_name(&a.name).is_ok());
    Ok(index)
}

/// 索引を書く。ディレクトリが無ければ作る。
pub fn save(home: &Path, index: &Index) -> Result<(), String> {
    std::fs::create_dir_all(home)
        .map_err(|e| format!("{} を作れませんでした: {e}", home.display()))?;
    let text = toml::to_string_pretty(index)
        .map_err(|e| format!("索引を組み立てられませんでした: {e}"))?;
    let path = index_path(home);
    std::fs::write(&path, text)
        .map_err(|e| format!("{} へ書けませんでした: {e}", path.display()))
}

impl Index {
    /// 名前で引く。
    pub fn find(&self, name: &str) -> Option<&AccountEntry> {
        self.accounts.iter().find(|a| a.name == name)
    }

    /// 登録する。同じ名前があれば `uk` と時刻を更新する。
    ///
    /// 戻り値は「新規だったか」。呼び出し側が上書きを表示できるようにする。
    pub fn upsert(&mut self, name: &str, uk: Option<String>, now: i64) -> bool {
        match self.accounts.iter_mut().find(|a| a.name == name) {
            Some(existing) => {
                existing.uk = uk;
                existing.added_at = now;
                false
            }
            None => {
                self.accounts.push(AccountEntry {
                    name: name.to_string(),
                    uk,
                    added_at: now,
                });
                true
            }
        }
    }

    /// 索引から外す。戻り値は外せたか。
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.name != name);
        let removed = self.accounts.len() != before;
        if removed && self.current == name {
            // 既定が消えたら、残っている先頭へ寄せる（空なら空文字）。
            self.current = self.accounts.first().map(|a| a.name.clone()).unwrap_or_default();
        }
        removed
    }

    /// 既定を切り替える。登録済みでない名前は拒む（綴り間違いで既定が
    /// 消えるのを防ぐ）。
    pub fn set_current(&mut self, name: &str) -> Result<(), String> {
        validate_name(name)?;
        if self.find(name).is_none() {
            return Err(format!(
                "アカウント {name} は登録されていません。`tbx login --name {name}` で追加してください。"
            ));
        }
        self.current = name.to_string();
        Ok(())
    }

    /// 登録済みの名前の集合（重複検出用）。
    #[allow(dead_code)]
    pub fn names(&self) -> BTreeSet<&str> {
        self.accounts.iter().map(|a| a.name.as_str()).collect()
    }
}

/// 使うアカウント名を決める。
///
/// 優先順: `--account` > 環境変数 `TBX_ACCOUNT` > 索引の `current` > `default`。
/// 明示指定（flag / env）は登録済みでなくてもそのまま返す。まだログインして
/// いない名前へ `login --name` できるようにするため。
pub fn resolve(home: &Path, flag: Option<&str>) -> Result<String, String> {
    if let Some(name) = flag {
        validate_name(name)?;
        return Ok(name.to_string());
    }
    if let Ok(from_env) = std::env::var("TBX_ACCOUNT") {
        let trimmed = from_env.trim();
        if !trimmed.is_empty() {
            validate_name(trimmed)?;
            return Ok(trimmed.to_string());
        }
    }
    let index = load(home)?;
    if !index.current.is_empty() {
        return Ok(index.current);
    }
    Ok(DEFAULT_NAME.to_string())
}

