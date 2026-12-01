//! マウント用の共有 Tokio ランタイム。WinFsp のコールバックは専用スレッドから
//! 同期呼び出しされるため、プロセスで 1 つを共有する。

use std::sync::OnceLock;

use tokio::runtime::{Handle, Runtime};

/// 共有ランタイム上で future を完了させる（ランタイム外のスレッドから呼ぶ）。
pub fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    handle().block_on(fut)
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// 遅延初期化した共有ランタイムのハンドル。
pub fn handle() -> Handle {
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .thread_name("tbx-mount")
                .build()
                .expect("マウント用ランタイムを作成できませんでした")
        })
        .handle()
        .clone()
}
