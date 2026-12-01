// `rustc-link-arg` は rlib の依存から最終バイナリへ伝播しない。DLL 未導入でも
// 起動できるよう遅延ロードをここでも発行する。
fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let feature_on = std::env::var("CARGO_FEATURE_WINFSP_BACKEND").is_ok();

    if os != "windows" || !feature_on {
        return;
    }

    if env == "msvc" {
        println!("cargo:rustc-link-lib=dylib=delayimp");
        println!("cargo:rustc-link-arg=/DELAYLOAD:winfsp-x64.dll");
    } else {
        println!("cargo:warning=WinFsp バックエンドは MSVC ターゲットでのみビルドできます");
    }
}
