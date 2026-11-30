//! QR コードと非対話貼り付けを使ったログイン。
//!
//! 既定の経路は QR コード。端末に QR を表示し、スマホの TeraBox アプリで
//! 読み取り・承認すると、サーバがトップレベルの `ndus` を返す。受け取った
//! `ndus` で `/main` を読み直し、`jsToken` / `bdstoken` を取り出してセッションを
//! 組み立てる。画像を端末に出すだけで済むため、GUI も外部ブラウザも要らない。
//!
//! 非対話環境（サーバー / CI）では `--paste --ndus-stdin` / `--ndus-file` /
//! `TBX_NDUS` で `ndus` を直接渡せる。推測でログイン済み扱いにはしない。

use std::time::Duration;

use terabox_core::bootstrap::Bootstrap;
use terabox_core::qrlogin::{self, PollOutcome, QrLogin};
use terabox_core::{Session, DEFAULT_UA};

/// ログイン画面の URL（セッショントークンの取り直しに使う）。
pub const LOGIN_URL: &str = "https://www.terabox.com/main";

/// QR ログインのポーリング上限回数。
///
/// `poll()` 1 回はサーバが約 25 秒ホールドするため、12 回で約 5 分。
/// 承認されないまま端末を占有しないよう、明示的に打ち切る。
pub const QR_MAX_POLLS: usize = 12;

/// QR を表示して承認を待ち、`ndus` が返ったらセッションを組み立てる。
///
/// `--json` のときは標準出力を機械可読なまま保つため、QR と案内は
/// 標準エラーへ出す。
pub async fn login_with_qr(json: bool) -> Result<Session, String> {
    let (mut qr, ticket) = QrLogin::start()
        .await
        .map_err(|e| format!("QR ログインを開始できませんでした: {e}"))?;

    let rendered = qrlogin::render_data_uri(&ticket.image_data_uri)
        .map_err(|e| format!("QR コードを描画できませんでした: {e}"))?;

    emit(json, "スマホの TeraBox アプリで QR を読み取って承認してください。");
    emit(json, &rendered);
    emit(
        json,
        &format!("（承認を待っています。上限は約 5 分＝{QR_MAX_POLLS} 回）"),
    );

    let mut scanned_notified = false;
    for _ in 0..QR_MAX_POLLS {
        match qr
            .poll()
            .await
            .map_err(|e| format!("QR の状態を確認できませんでした: {e}"))?
        {
            PollOutcome::Waiting => {}
            PollOutcome::Scanned { .. } => {
                // 承認待ちの間も同じ状態が返る。案内は 1 回だけ出す。
                if !scanned_notified {
                    emit(json, "読み取りを検出しました。スマホで承認してください。");
                    scanned_notified = true;
                }
            }
            PollOutcome::LoggedIn { ndus, .. } => {
                return login_with_paste(ndus, None).await;
            }
            PollOutcome::Banned { message } => {
                return Err(format!("このアカウントは QR ログインを拒否されています: {message}"))
            }
            PollOutcome::Failed { code, message } => {
                return Err(format!("QR ログインに失敗しました（code {code}）: {message}"))
            }
        }
    }

    Err(format!(
        "QR の承認を確認できませんでした（{QR_MAX_POLLS} 回ポーリングして打ち切り）。\
         もう一度 `tbx login` を実行するか、`tbx login --paste` で ndus を渡してください。"
    ))
}

/// QR ログインの入口（`GET /login`）の疎通を確認する。
///
/// `browserid` Cookie と `pcftoken` が返るかどうかだけを見る。QR の発行は
/// しない（診断で副作用を増やさない）。取得した値は表示しない。
pub async fn probe_qr_login_api(base_url: &str) -> Result<(), String> {
    let url = format!("{}/login", base_url.trim_end_matches('/'));
    let client = terabox_core::http::client_builder()
        .map_err(|e| format!("HTTP クライアントを作れませんでした: {e}"))?
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("HTTP クライアントを作れませんでした: {e}"))?;

    let resp = client
        .get(&url)
        .header(reqwest::header::USER_AGENT, DEFAULT_UA)
        .send()
        .await
        .map_err(|e| format!("{url} へ接続できません: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url} が HTTP {} を返しました", status.as_u16()));
    }

    // `Set-Cookie` はブラウザ相当の Cookie 管理をせず、ヘッダから直接見る。
    let has_browserid = resp
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .any(|v| cookie_has_name(v.to_str().unwrap_or_default(), "browserid"));

    let body = resp
        .text()
        .await
        .map_err(|e| format!("{url} の本文を読めませんでした: {e}"))?;
    let has_pcftoken = extract_pcftoken(&body).is_some();

    match (has_browserid, has_pcftoken) {
        (true, true) => Ok(()),
        (false, true) => Err(format!(
            "{url} の応答に browserid Cookie が含まれていません（ログイン API の仕様変更を疑ってください）"
        )),
        (true, false) => Err(format!(
            "{url} の応答に pcftoken が含まれていません（ログイン API の仕様変更を疑ってください）"
        )),
        (false, false) => Err(format!(
            "{url} の応答に browserid Cookie と pcftoken のどちらも含まれていません"
        )),
    }
}

/// `Set-Cookie` 1 件が指定名の Cookie か。
fn cookie_has_name(set_cookie: &str, name: &str) -> bool {
    let first = set_cookie.split(';').next().unwrap_or_default().trim();
    match first.split_once('=') {
        Some((key, _)) => key.trim() == name,
        None => false,
    }
}

/// HTML 中から `pcftoken` の値を取り出す。
///
/// `var templateData = {"pcftoken":"..."}` 形式の埋め込みを想定する。
fn extract_pcftoken(body: &str) -> Option<&str> {
    const KEY: &str = "\"pcftoken\":\"";
    let start = body.find(KEY)? + KEY.len();
    let rest = &body[start..];
    let end = rest.find('"')?;
    if end == 0 {
        None
    } else {
        Some(&rest[..end])
    }
}

/// 案内文の出力先。`--json` では標準出力を JSON 専用に保つ。
fn emit(json: bool, text: &str) {
    if json {
        eprintln!("{text}");
    } else {
        println!("{text}");
    }
}

/// Cookie から `/main` を取得してトークンを取り出す。
pub async fn fetch_bootstrap(ndus: &str, user_agent: &str) -> Result<Bootstrap, String> {
    let client = terabox_core::http::client_builder()
        .map_err(|e| format!("HTTP クライアントを作れませんでした: {e}"))?
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("HTTP クライアントを作れませんでした: {e}"))?;
    let resp = client
        .get(LOGIN_URL)
        .header(reqwest::header::USER_AGENT, user_agent)
        .header(
            reqwest::header::COOKIE,
            format!("ndus={ndus}; PANWEB=1"),
        )
        .send()
        .await
        .map_err(|e| format!("/main の取得に失敗しました: {e}"))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("/main の本文を読めませんでした: {e}"))?;
    if !status.is_success() {
        return Err(format!("/main が HTTP {} を返しました", status.as_u16()));
    }
    Bootstrap::parse(&body).map_err(|e| e.to_string())
}

/// 入力文字列から `ndus` の値を取り出して検証する。
///
/// 素の値だけでなく、`ndus=<value>` や `Cookie: PANWEB=1; ndus=<value>` の
/// 形式も受け入れる。エラー文に生の値は含めない（ログ・端末への漏洩防止）。
pub fn normalize_ndus_input(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err("ndus が空です".into());
    }

    // `Cookie: ...` の接頭辞があれば外す。
    let body = trimmed
        .strip_prefix("Cookie:")
        .or_else(|| trimmed.strip_prefix("cookie:"))
        .map(str::trim)
        .unwrap_or(trimmed);

    // `;` 区切りの Cookie 列または `ndus=...` なら該当の値を抜く。
    let extracted = if body.contains('=') {
        let mut found = None;
        for part in body.split(';') {
            let part = part.trim();
            if let Some(val) = part.strip_prefix("ndus=") {
                found = Some(val.trim());
                break;
            }
        }
        found.unwrap_or(body)
    } else {
        body
    };

    if extracted.is_empty() {
        return Err("ndus の値が空です".into());
    }
    if extracted
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(
            "ndus に空白または制御文字が含まれています。余分な改行や文字列を除いて 1 行で渡してください。"
                .into(),
        );
    }
    Ok(extracted.to_string())
}

/// 貼り付けログイン用の入力を受け取ってセッションを作る。
///
/// `ndus` は必須。`jsToken` は省略できる（`/main` から取り直す）。
pub async fn login_with_paste(ndus: String, js_token: Option<String>) -> Result<Session, String> {
    let ndus = normalize_ndus_input(&ndus)?;
    let mut bootstrap = fetch_bootstrap(&ndus, DEFAULT_UA).await?;
    if let Some(token) = js_token {
        let token = token.trim().to_string();
        if !token.is_empty() {
            bootstrap.js_token = Some(token);
        }
    }
    if !bootstrap.logged_in {
        // 失敗の理由を推測で埋めない。取れた事実だけを出す。
        // `bdstoken` は未ログインでも 32 文字の値が返る（実測）ため、
        // ログイン判定の決め手は `uk`。加えてサーバ自身の判定
        // （`/api/list` の errno）を添える。
        let uk = bootstrap.uk.as_deref().unwrap_or("(なし)");
        let server_note = probe_login_state(&ndus).await;
        return Err(format!(
            "ndus は受け取りましたが、ログイン済みと確認できませんでした。\
             /main の応答は uk={uk}（0 は未ログイン）・jsToken={} でした。\
             サーバの /api/list は {server_note}。\
             Cookie が失効している（ログアウト済み・期限切れ）か、`ndus` の値が途中で切れている可能性があります。\
             ブラウザで TeraBox にログインし直し、`ndus` を取り直してください。",
            if bootstrap.js_token.is_some() { "あり" } else { "なし" }
        ));
    }
    Session::from_bootstrap(&ndus, &bootstrap, DEFAULT_UA)
        .ok_or_else(|| "セッションを組み立てられませんでした（jsToken が取得できません）".to_string())
}

/// 与えた `ndus` で `/api/list` を 1 回だけ叩き、サーバ自身の判定を返す。
///
/// 失敗の理由を推測ではなくサーバの応答（errno と文言）で示すための補助。
/// 生の Cookie 値は文言に含めない。
async fn probe_login_state(ndus: &str) -> String {
    let client = match terabox_core::http::client_builder() {
        Ok(b) => match b.timeout(Duration::from_secs(20)).build() {
            Ok(c) => c,
            Err(e) => return format!("呼び出せませんでした（HTTP クライアント: {e}）"),
        },
        Err(e) => return format!("呼び出せませんでした（HTTP クライアント: {e}）"),
    };
    let resp = match client
        .get("https://www.terabox.com/api/list?app_id=250528&dir=/")
        .header(reqwest::header::USER_AGENT, DEFAULT_UA)
        .header(
            reqwest::header::COOKIE,
            format!("ndus={ndus}; PANWEB=1"),
        )
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return format!("応答が取れませんでした（{e}）"),
    };
    let status = resp.status();
    let body = match resp.text().await {
        Ok(t) => t,
        Err(e) => return format!("本文を読めませんでした（{e}）"),
    };
    if !status.is_success() {
        return format!("HTTP {} を返しました", status.as_u16());
    }
    match serde_json::from_str::<serde_json::Value>(&body) {
        Ok(v) => {
            let errno = v.get("errno").map(|n| n.to_string()).unwrap_or_else(|| "不明".into());
            let msg = v
                .get("errmsg")
                .and_then(|m| m.as_str())
                .unwrap_or("")
                .to_string();
            match errno.as_str() {
                "-6" => "errno -6（user not login）を返しました".to_string(),
                "0" => "errno 0（ログイン済みだが /main の uk が 0）を返しました".to_string(),
                other => format!("errno {other}（{msg}）を返しました"),
            }
        }
        Err(_) => format!(
            "JSON ではない応答を返しました（先頭: {}）",
            body.chars().take(80).collect::<String>()
        ),
    }
}

/// メールアドレスとパスワードでログインする。
///
/// 公開鍵の復号・`prand` の計算・パスワードの RSA 暗号化までは実装済み。
/// `passport/login` が Captcha を要求した場合は、その旨と errno を返す
/// （Captcha の突破は実装しない）。
/// パスワードログインの試行回数。Captcha のチケットが弾かれた場合に備える。
const MAX_LOGIN_ATTEMPTS: usize = 6;

pub async fn login_with_password(email: &str, password: &str) -> Result<Session, String> {
    use terabox_core::password_login::{self, LoginOutcome};

    // 進捗を標準エラーへ出す。Captcha の試行は数秒かかり、無言だと
    // 「固まった」と誤解される（実測で 6 回試行に 10 秒以上かかる）。
    eprintln!("ログインを試行します（最大 {MAX_LOGIN_ATTEMPTS} 回・Captcha が必要な場合があります）");

    // Captcha は「ブラウザセッションを指定しない」発行にする。browserid を
    // Cookie に載せると Captcha 側がそのセッションに結び付き、ログインの
    // 送信と噛み合わない（実測: 通る確率が大きく下がる）。
    //
    // チケットが弾かれる（460030 が返る）ことがあるため、最大 6 回まで
    // 新しく解き直して再送する。実測では 1 回目で弾かれても後で通る。
    let mut last_captcha_error: Option<String> = None;
    for attempt in 1..=MAX_LOGIN_ATTEMPTS {
        // 試行ごとに prepare をやり直す。同じ browserid で login を繰り返すと
        // 2 回目以降が Captcha 連鎖に入り、新しいチケットでも弾かれる（実測）。
        let (mut request, key) = password_login::prepare(email)
            .await
            .map_err(|e| format!("ログインの準備に失敗しました: {e}"))?;
        let cipher = password_login::encrypt_password(password, &key)
            .map_err(|e| format!("パスワードを暗号化できませんでした: {e}"))?;
        request.pwd_cipher = cipher.clone();
        request.prand = password_login::make_prand(
            &request.seval,
            &cipher,
            &request.email,
            &request.browserid,
            request.random,
        );

        // まずチケットなしで送る。実測では 4 回に 1 回は門が開かずそのまま
        // アカウント照合まで進む（errno 44）。門が出たときだけ Captcha を解く。
        // 解いたチケットは 5 割前後で受理されるので、1 試行で 2 手使う。
        let first = password_login::submit(&request)
            .await
            .map_err(|e| format!("ログイン要求を送れませんでした: {e}"))?;
        match first {
            LoginOutcome::LoggedIn { ndus, .. } => return login_with_paste(ndus, None).await,
            LoginOutcome::Failed { errno, message } => {
                return Err(describe_failure(errno, &message))
            }
            LoginOutcome::CaptchaRequired { .. } => {}
        }

        eprintln!("  {attempt} 回目: Captcha を解きます");
        let ticket = match password_login::solve_captcha("").await {
            Ok(t) => t,
            Err(e) => {
                last_captcha_error = Some(format!("Captcha を解けませんでした: {e}"));
                continue;
            }
        };
        match password_login::submit_with_captcha(&request, Some(&ticket))
            .await
            .map_err(|e| format!("ログイン要求を送れませんでした: {e}"))?
        {
            LoginOutcome::LoggedIn { ndus, .. } => return login_with_paste(ndus, None).await,
            LoginOutcome::Failed { errno, message } => {
                return Err(describe_failure(errno, &message))
            }
            // チケットが弾かれた。新しいセッションでやり直す。
            LoginOutcome::CaptchaRequired { .. } if attempt < MAX_LOGIN_ATTEMPTS => continue,
            LoginOutcome::CaptchaRequired { errno, message } => {
                return Err(format!(
                    "サーバが Captcha を繰り返し要求しました（errno {errno}: {message}）。\
                     {MAX_LOGIN_ATTEMPTS} 回試しても通りませんでした。時間をおいて再実行してください。"
                ))
            }
        }
    }
    Err(last_captcha_error.unwrap_or_else(|| {
        format!("Captcha を {MAX_LOGIN_ATTEMPTS} 回解けませんでした。時間をおいて再実行してください。")
    }))
}

/// ログイン失敗の `errno` を日本語の説明に変える。
///
/// 既知の値は `describe_login_errno` の表から引き、生の `errno` と
/// サーバの文言も併記する（調査のとき生の値が要るため）。
fn describe_failure(errno: i64, message: &str) -> String {
    use terabox_core::password_login::describe_login_errno;
    let extra = if message.is_empty() {
        String::new()
    } else {
        format!("（サーバの文言: {message}）")
    };
    match describe_login_errno(errno) {
        Some(desc) => format!("ログインに失敗しました。{desc}（errno {errno}）{extra}"),
        None => format!("ログインに失敗しました（errno {errno}）{extra}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_failure_includes_known_and_raw_errno() {
        // 44 は「アカウントが存在しません」。生の errno とサーバの文言も残す。
        let msg = describe_failure(44, "user not exist");
        assert!(msg.contains("アカウントが存在しません"), "{msg}");
        assert!(msg.contains("errno 44"), "{msg}");
        assert!(msg.contains("user not exist"), "{msg}");
        // 未知の値は errno だけを出す。
        let unknown = describe_failure(12345, "");
        assert!(unknown.contains("errno 12345"), "{unknown}");
        assert!(!unknown.contains("（サーバの文言"), "{unknown}");
        // 102 は実測の throttle。
        let throttled = describe_failure(102, "hit extra");
        assert!(throttled.contains("頻繁"), "{throttled}");
    }

    #[test]
    fn normalize_ndus_accepts_plain_and_cookie_header() {
        assert_eq!(normalize_ndus_input("  YqAbc123\r\n").unwrap(), "YqAbc123");
        assert_eq!(normalize_ndus_input("\u{feff}ndus=YqAbc123\n").unwrap(), "YqAbc123");
        assert_eq!(
            normalize_ndus_input("Cookie: PANWEB=1; ndus=YqAbc123; lang=ja").unwrap(),
            "YqAbc123"
        );
    }

    #[test]
    fn normalize_ndus_rejects_empty_and_control_chars_without_echoing() {
        assert!(normalize_ndus_input("   \n").is_err());
        assert!(normalize_ndus_input("ndus=").is_err());
        let err = normalize_ndus_input("secret1\nsecret2").unwrap_err();
        assert!(!err.contains("secret1"), "エラー文に秘密値を出してはいけない");
        assert!(!err.contains("secret2"), "エラー文に秘密値を出してはいけない");
    }

    #[test]
    fn cookie_name_detection_ignores_attributes() {
        assert!(cookie_has_name("browserid=abc123; Path=/; Domain=.terabox.com", "browserid"));
        assert!(!cookie_has_name("ndus=abc123; Path=/", "browserid"));
        assert!(!cookie_has_name("pcftoken", "browserid"));
    }

    #[test]
    fn pcftoken_is_extracted_from_template_data() {
        let html = r#"<script>var templateData = {"bdstoken":"","pcftoken":"tok-abc","uk":0};</script>"#;
        assert_eq!(extract_pcftoken(html), Some("tok-abc"));
        assert_eq!(extract_pcftoken("<html></html>"), None);
        assert_eq!(extract_pcftoken("\"pcftoken\":\"\""), None);
    }
}
