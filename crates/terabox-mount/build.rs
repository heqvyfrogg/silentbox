fn main() {
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let feature_on = std::env::var("CARGO_FEATURE_WINFSP_BACKEND").is_ok();

    if !feature_on {
        return;
    }

    if env == "msvc" {
        println!("cargo:rustc-link-lib=dylib=delayimp");
        println!("cargo:rustc-link-arg=/DELAYLOAD:winfsp-x64.dll");
    } else {
        println!("cargo:warning=WinFsp バックエンドは MSVC ターゲットでのみビルドできます");
    }
}
