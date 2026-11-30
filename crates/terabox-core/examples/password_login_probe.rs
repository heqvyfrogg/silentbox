//! メール + パスワードのログインを最後まで組み立てる実測（Captcha 込み）。
//!
//! 使い方: `cargo run -p terabox-core --example password_login_probe -- <email> <password>`
//!
//! 引数が無い場合は存在しないアドレスを使う。その場合でも
//! `code 44`（`user not exist`）が返れば、Captcha の門は開いて
//! 「アカウント照合まで進んだ」ことを示す（資格情報の正誤ではない）。
use terabox_core::password_login::{self, LoginOutcome};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let email = args.next().unwrap_or_else(|| "probe@example.com".into());
    let password = args.next().unwrap_or_else(|| "dummy-password-123".into());

    let (mut request, key) = match password_login::prepare(&email).await {
        Ok(v) => v,
        Err(e) => {
            println!("prepare 失敗: {e}");
            return;
        }
    };
    let cipher = password_login::encrypt_password(&password, &key).expect("encrypt");
    request.pwd_cipher = cipher.clone();
    request.prand = password_login::make_prand(
        &request.seval,
        &cipher,
        &request.email,
        &request.browserid,
        request.random,
    );
    println!(
        "prand={} 文字 / pwd={} 文字 / seval={} 文字",
        request.prand.len(),
        request.pwd_cipher.len(),
        request.seval.len()
    );

    // 1 回目は送らない（チケットなしの試行が Captcha 連鎖に影響するかを切り分ける）
    match Ok::<LoginOutcome, String>(LoginOutcome::CaptchaRequired { errno: 0, message: String::new() }) {
        Ok(LoginOutcome::CaptchaRequired { errno, message }) => {
            println!("チケットなし: Captcha 要求（errno {errno}: {message}）");
        }
        Ok(other) => {
            println!("チケットなしで返った: {other:?}");
            return;
        }
        Err(e) => {
            println!("チケットなしで失敗: {e}");
            return;
        }
    }

    // 2 回目: Captcha を解いてチケット付きで送る
    let mut ticket = match password_login::solve_captcha("").await {
        Ok(t) => t,
        Err(e) => {
            println!("CAPTCHA_FAIL: {e}");
            return;
        }
    };
    println!("チケット={} 文字 / expire={}", ticket.token.len(), ticket.expire);
    for attempt in 1..=3 {
        match password_login::submit_with_captcha(&request, Some(&ticket)).await {
            Ok(outcome @ LoginOutcome::CaptchaRequired { .. }) if attempt < 3 => {
                println!("試行 {attempt}: 460030 のため作り直す");
                println!("応答: {outcome:?}");
                match password_login::solve_captcha("").await {
                    Ok(t) => ticket = t,
                    Err(e) => {
                        println!("Captcha の作り直しに失敗: {e}");
                        break;
                    }
                }
            }
            Ok(outcome) => {
                println!("LOGIN_OUTCOME: {outcome:?}");
                break;
            }
            Err(e) => {
                println!("試行 {attempt}: 失敗 {e}");
                break;
            }
        }
    }
}
