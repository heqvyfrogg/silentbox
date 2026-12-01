//! TeraBox プロトコルクライアントの中核。OS 固有 API と TUI に依存しない。

pub mod api;
pub mod bootstrap;
pub mod captcha;
pub mod config;
pub mod error;
pub mod http;
pub mod models;
pub mod password_login;
pub mod percent;
pub mod qrlogin;
pub mod session;
pub mod store;
pub mod transfer;
pub mod vfs;

// 暗号化バックエンド（rclone crypt 互換）。既定では含めない。
#[cfg(feature = "crypt")]
pub mod crypt;
#[cfg(feature = "crypt")]
pub mod eme;

pub use bootstrap::Bootstrap;
pub use error::{ApiError, TbxError};
pub use models::{FsEntry, QuotaInfo, ShareInfo};
pub use session::Session;

/// セッション Cookie 方式の Web API を使うためこちらを採る。
pub const APP_ID_WEB: &str = "250528";

/// アプリ版。既定では使わない。
pub const APP_ID_APP: &str = "16892322";

/// dlink 取得時と実ダウンロード時で同じ値を使う（食い違うと 403 になる）。
pub const DEFAULT_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// ブラウザ経由の Cookie として付与する固定値。
pub const PANWEB: &str = "1";
