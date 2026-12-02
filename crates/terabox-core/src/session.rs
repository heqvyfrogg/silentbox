//! セッション情報。秘密情報（`ndus` / `js_token` / `bdstoken`）は `Debug` で必ず伏せる。

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::bootstrap::Bootstrap;

/// TeraBox のログインセッション。
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    /// `ndus` Cookie。数日で失効する。
    pub ndus: String,
    /// 読み取り系 API の必須パラメータ。
    pub js_token: String,
    /// 書き込み系 API の必須パラメータ。未ログインでは空。
    pub bdstoken: Option<String>,
    pub uk: Option<String>,
    /// dlink 取得と実 DL で一致させる必要がある。
    pub user_agent: String,
    /// epoch 秒。
    pub acquired_at: i64,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 値は絶対に出さない。
        f.debug_struct("Session")
            .field("ndus", &Redacted::new(&self.ndus))
            .field("js_token", &Redacted::new(&self.js_token))
            .field("bdstoken", &self.bdstoken.as_deref().map(Redacted::new))
            .field("uk", &self.uk)
            .field("user_agent", &self.user_agent)
            .field("acquired_at", &self.acquired_at)
            .finish()
    }
}

/// 値を伏せたまま長さだけ見せるラッパ。
struct Redacted<'a>(&'a str);

impl<'a> Redacted<'a> {
    fn new(value: &'a str) -> Self {
        Self(value)
    }
}

impl fmt::Debug for Redacted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<redacted {} bytes>", self.0.len())
    }
}

impl Session {
    /// 起動情報と `ndus` から組み立てる。
    pub fn from_bootstrap(ndus: &str, bootstrap: &Bootstrap, user_agent: &str) -> Option<Self> {
        let js_token = bootstrap.js_token.clone()?;
        Some(Self {
            ndus: ndus.to_string(),
            js_token,
            bdstoken: bootstrap.bdstoken.clone(),
            uk: bootstrap.uk.clone(),
            user_agent: user_agent.to_string(),
            acquired_at: now_epoch(),
        })
    }

    /// 書き込み系 API を呼べるか。
    pub fn can_write(&self) -> bool {
        self.bdstoken.as_deref().map(|t| !t.is_empty()).unwrap_or(false)
    }

    /// `jsToken` を取り直したときに使う。`uk` が "0" のときは既存値を残す。
    pub fn refresh_from(&mut self, bootstrap: &Bootstrap) {
        if let Some(token) = &bootstrap.js_token {
            self.js_token = token.clone();
        }
        if let Some(token) = &bootstrap.bdstoken {
            if !token.is_empty() {
                self.bdstoken = Some(token.clone());
            }
        }
        if let Some(uk) = &bootstrap.uk {
            if uk != "0" {
                self.uk = Some(uk.clone());
            }
        }
        self.acquired_at = now_epoch();
    }

    /// `uk` が無ければ「不明」。
    pub fn account_label(&self) -> String {
        match &self.uk {
            Some(uk) if !uk.is_empty() && uk != "0" => format!("uk={uk}"),
            _ => "uk=不明".to_string(),
        }
    }

    pub fn age_seconds(&self) -> i64 {
        now_epoch().saturating_sub(self.acquired_at)
    }
}

fn now_epoch() -> i64 {
    chrono::Utc::now().timestamp()
}

