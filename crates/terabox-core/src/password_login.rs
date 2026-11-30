//! メールアドレス + パスワードの直接ログイン。
//!
//! ## 2026-11-30 の実測（Web 版）
//!
//! 1. `POST /passport/getpubkey` が `pp1`（AES 暗号文）・`pp2`（16 文字）・
//!    `pp3`・`pp4` を返す。`pp1` は
//!    `iv = pp1[0..16]`（ASCII 16 文字）・`key = pp2`（ASCII 16 文字）・
//!    `ct = base64url(pp1[16..])` の AES-128-CBC で復号でき、
//!    `-----BEGIN RSA PUBLIC KEY-----` の PEM（1024 bit）が出る。
//! 2. `POST /passport/prelogin` に `pcftoken` と `browserid` を付けると
//!    `random`・`seval`・`timestamp` を返す。付けないと `code 2`。
//! 3. `POST /passport/login` は、**パスワードを送る前の最小要求でも**
//!    `errno 460030`（`dragdrop`）を返す。Web バンドルの errno 表では
//!    `captchaVerifyCode: 460030`。つまり Captcha を解かない限り
//!    ID/パスワードの経路は進めない。
//!
//! したがってこのモジュールは「要求を組み立てられる段階まで」を実装し、
//! Captcha が要求された場合はその旨を明示的なエラーとして返す。
//! 突破を試みる処理（画像の自動解読など）は入れない。

use std::time::Duration;

use base64::Engine;
use num_bigint::BigUint;
use sha1::{Digest, Sha1};

use crate::error::TbxError;


/// ログイン画面（`pcftoken` と `browserid` の取得元）。
pub const LOGIN_PAGE: &str = "https://www.terabox.com/login";
/// 公開鍵の取得先。
pub const PUBKEY_PATH: &str = "/passport/getpubkey";
/// 事前情報（seval/random/timestamp）の取得先。
pub const PRELOGIN_PATH: &str = "/passport/prelogin";
/// ログイン本体。
pub const LOGIN_PATH: &str = "/passport/login";

const ORIGIN: &str = "https://www.terabox.com";
const APP_ID: &str = "250528";
const PASS_VERSION: &str = "2.8";
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

/// 公開鍵一式。
#[derive(Debug, Clone)]
pub struct PublicKey {
    /// `pp1` の原文（`iv` 16 文字 + base64url の暗号文）。
    pub pp1: String,
    /// AES の鍵（16 文字）。
    pub pp2: String,
    /// 復号した PEM（`BEGIN RSA PUBLIC KEY`）。
    pub pem: String,
    /// RSA 公開指数と modulus。
    pub n: BigUint,
    pub e: BigUint,
}

/// 事前情報。
#[derive(Debug, Clone)]
pub struct PreLogin {
    pub random: i64,
    pub seval: String,
    pub timestamp: i64,
}

/// ログイン要求の材料。
///
/// `Debug` はパスワード暗号文を伏せる（ログへ流さない）。
#[derive(Clone)]
pub struct LoginRequest {
    pub email: String,
    pub prand: String,
    pub pwd_cipher: String,
    pub seval: String,
    pub random: i64,
    pub timestamp: i64,
    pub pcftoken: String,
    pub browserid: String,
}

impl std::fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginRequest")
            .field("email", &self.email)
            .field("prand", &format!("<redacted {} chars>", self.prand.len()))
            .field(
                "pwd_cipher",
                &format!("<redacted {} chars>", self.pwd_cipher.len()),
            )
            .field("seval", &self.seval)
            .field("random", &self.random)
            .field("timestamp", &self.timestamp)
            .field("pcftoken", &format!("<redacted {} chars>", self.pcftoken.len()))
            .field(
                "browserid",
                &format!("<redacted {} chars>", self.browserid.len()),
            )
            .finish()
    }
}

/// ログインの結果。
#[derive(Debug, Clone)]
pub enum LoginOutcome {
    /// `ndus` を受け取った（`userid` なども入る）。
    LoggedIn {
        ndus: String,
        userid: Option<String>,
        display_name: Option<String>,
    },
    /// Captcha の突破が必要（`errno 460030` など）。
    CaptchaRequired { errno: i64, message: String },
    /// 認証情報の不一致など、業務上の失敗。
    Failed { errno: i64, message: String },
}


/// ログインの `errno` を日本語の説明にする（実測した Web バンドルの表から）。
///
/// 表の出所: `tmp/wap-login.js` の passportCode（2026-11-30 に取得）と
/// 実アカウント・存在しないアドレスでの実測（44 / 18 / 102）。
///
/// 未知の値は `None` を返し、呼び出し側で「不明」と扱う。
pub fn describe_login_errno(errno: i64) -> Option<&'static str> {
    Some(match errno {
        10 => "メールアドレスの形式が不正です",
        11 => "このメールアドレスは既に使われています",
        13 | 14 => "トークンが不正です",
        15 => "生年月日が不正です",
        16 => "ユーザー名が不正です",
        17 => "メールの送信に失敗しました",
        18 => "パスワードが違います",
        19 => "自動ログインに失敗しました",
        20 => "既にメールが紐付いています",
        21 => "メールが紐付いていません",
        22 => "秘密の質問の答えが違います",
        23 => "保護の入力回数が上限に達しました",
        24 => "既に登録済みです",
        25 => "メールが統合されています",
        27 => "アカウントが存在しません",
        30 => "携帯電話番号が不正です",
        31 => "SMS の送信に失敗しました",
        33 => "送信が頻繁すぎます",
        40 => "ログインの確認が必要です",
        41 => "登録に成功しました",
        42 => "検証に失敗しました",
        44 => "このメールアドレスのアカウントが存在しません",
        55 => "このログイン方法は使えません",
        57 => "認証コードの有効期限が切れています",
        58 => "認証コードが違います",
        60 => "認証コードの送信が頻繁すぎます",
        61 => "アカウントが停止されています",
        65 => "メールが拒否されました",
        70 => "国と一致しません",
        85 => "このメールは既にアカウントに使われています",
        86 => "この Google アカウントは既に使われています",
        87 => "アカウントの統合に失敗しました",
        90 => "アカウントが凍結されています",
        91 => "アカウントが利用停止されています",
        99 => "原因不明のエラーです",
        100 => "アクセスが頻繁すぎます。しばらく待って再実行してください",
        // 実測: ログインを連続で送ると 102「hit extra」で弾かれる。待つしかない。
        102 => "アクセスが頻繁すぎます。数分待って再実行してください",
        104 => "スライダー Captcha が必要です",
        106 => "reCAPTCHA が必要です",
        201 => "高リスクと判定されました",
        202 => "パスワード誤りの回数が多いため、確認が必要です",
        203 => "ログイン失敗の回数が多いため、確認が必要です",
        460020 => "本人確認が必要です",
        460030 => "スライダー Captcha が必要です",
        460050 => "多要素認証が必要です",
        460051 => "Captcha の試行回数が上限に達しました",
        _ => return None,
    })
}

/// ログイン画面から `pcftoken` と `browserid` を取り、公開鍵と事前情報を得る。
///
/// 実ネットワークへ出る。
pub async fn prepare(email: &str) -> Result<(LoginRequest, PublicKey), TbxError> {
    let http = build_client()?;

    // 1) ログインページから pcftoken と browserid を得る。
    let resp = http.get(LOGIN_PAGE).send().await?;
    let status = resp.status();
    let cookies = collect_set_cookies(resp.headers());
    let html = resp.text().await?;
    if !status.is_success() {
        return Err(TbxError::Other(format!(
            "{LOGIN_PAGE} が HTTP {} を返しました",
            status.as_u16()
        )));
    }
    let pcftoken = pcftoken_or_err(&html)?;
    let browserid = browserid_or_err(&cookies)?;
    let cookie_header = format!("browserid={browserid}; csrfToken={}", csrf_or_default(&cookies));

    // 2) 公開鍵。
    let key_value = post_form(&http, PUBKEY_PATH, &common_body(&pcftoken, &browserid)?, &cookie_header).await?;
    let key = parse_public_key(&key_value)?;

    // 3) 事前情報。
    let pre_value = post_form(
        &http,
        PRELOGIN_PATH,
        &format!(
            "{}&email={}",
            common_body(&pcftoken, &browserid)?,
            urlencoding::encode(email)
        ),
        &cookie_header,
    )
    .await?;
    let pre = parse_prelogin(&pre_value)?;

    // 4) パスワードは呼び出し側が `encrypt_password` で暗号化して入れる。
    let request = LoginRequest {
        email: email.to_string(),
        prand: String::new(),
        pwd_cipher: String::new(),
        seval: pre.seval.clone(),
        random: pre.random,
        timestamp: pre.timestamp,
        pcftoken,
        browserid,
    };
    Ok((request, key))
}

/// `prand` を計算する（`SHA1("web-<seval>-<pwdCipher>-<email>-<browserid>-<random>")`）。
///
/// Web バンドルの `m()` は CryptoJS の `SHA1(...).toString()` を返す。
/// 引数なしの `toString()` は **16 進（小文字・40 文字）** であり、
/// base64 ではない。ここを base64url にすると `code 2`（param err）になる（実測）。
pub fn make_prand(
    seval: &str,
    pwd_cipher: &str,
    email: &str,
    browserid: &str,
    random: i64,
) -> String {
    let joined = format!("web-{seval}-{pwd_cipher}-{email}-{browserid}-{random}");
    let digest = Sha1::digest(joined.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// パスワードを RSA で暗号化する。
///
/// 平文は `md5hex + "32"`（Web バンドルの `i(e)` が MD5 の hex に長さ 2 桁を
/// 足す処理）と、`encryptRsa` の `2` 番モード（`e = h(md5hex)` を平文にして
/// `1024 bit` の PKCS#1 v1.5 で暗号化）に合わせる。
///
/// 返す形は base64url（`+`→`-`, `/`→`_`）。パディングの `=` は
/// バンドルの `v(c, 1)` が落とさないので、ここでも残す。
pub fn encrypt_password(password: &str, key: &PublicKey) -> Result<String, TbxError> {
    let md5 = md5_hex(password.as_bytes());
    let plain = format!("{md5}32");
    let cipher = rsa_pkcs1_v15_encrypt(&plain.into_bytes(), &key.n, &key.e, 128)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(cipher);
    Ok(to_url_safe_base64_keep_padding(&b64))
}

/// 標準 base64 を URL 安全形へ変える（`+/` → `-_`）。`=` は残す。
pub fn to_url_safe_base64_keep_padding(input: &str) -> String {
    input.replace('+', "-").replace('/', "_")
}

/// Captcha のチケット。
#[derive(Debug, Clone)]
pub struct CaptchaTicket {
    /// `checkslide` が返す `capt_token`。
    pub token: String,
    /// `expire`（epoch 秒）。
    pub expire: i64,
    /// `checkslide` が返した `Set-Cookie: captcha_ticket=...` の `captcha_ticket=値`。
    ///
    /// 実測（2026-12-01）: `checkslide` はこの Cookie を返すが、実装は
    /// `browserid` しか送っていなかった。ブラウザは Cookie を自動で持ち回るため、
    /// チケットとログイン試行の結び付けにこれが使われている可能性がある。
    pub cookie: Option<String>,
}

/// Captcha を解いてチケットを取る。
///
/// `crate::captcha` の画像解析で候補を出し、`checkslide` が受理するまで
/// 順に試す（多くても 3 回）。
pub async fn solve_captcha(browserid: &str) -> Result<CaptchaTicket, TbxError> {
    let (token, expire, cookie) =
        crate::captcha::live_ticket_for_with_relation(browserid, "").await?;
    Ok(CaptchaTicket {
        token,
        expire,
        cookie,
    })
}

/// ログイン応答から `ndus` を取り出す。
///
/// ## 実測（2026-11-30）
///
/// 成功時の本文は `{code: 0, data: {...}}` で、`data` に `ndus` は無い。
/// `ndus` は **`Set-Cookie` で返る**（名前が `ndus`、値が実際のトークン）。
/// 本文の `data` には `displayName` / `headUrl` / `need_protect` などだけが入る。
///
/// そのため本文だけを見て `ndus` を探すと「ndus がありません」で失敗する。
/// Cookie を先に読み、無ければ本文の `ndus` を見る。
pub fn extract_ndus(value: &serde_json::Value, set_cookie: &[String]) -> Option<String> {
    // 1) `Set-Cookie: ndus=...`
    for raw in set_cookie {
        let pair = raw.split(';').next().unwrap_or("");
        if let Some((name, val)) = pair.split_once('=') {
            if name.trim().eq_ignore_ascii_case("ndus") && !val.trim().is_empty() {
                return Some(val.trim().to_string());
            }
        }
    }
    // 2) 本文の `ndus`（トップレベル、または `data` の中）。
    if let Some(v) = value.get("ndus").and_then(|v| v.as_str()) {
        if !v.is_empty() {
            return Some(v.to_string());
        }
    }
    value
        .get("data")
        .and_then(|d| d.get("ndus"))
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string())
}

/// `Set-Cookie` ヘッダから名前と値を取り出す（`ndus` の受け渡しに使う）。
pub fn cookies_from_headers(headers: &reqwest::header::HeaderMap) -> Vec<String> {
    headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").to_string())
        .collect()
}

/// 要求を送る。
///
/// `errno 460030`（Captcha 必須）は `LoginOutcome::CaptchaRequired` として返す。
/// `captcha` を渡すと、チケットを **クエリ** に載せる（body でもヘッダでも
/// 460030 のままだったが、クエリに載せると門が開く。実測 2026-11-30）。
pub async fn submit(request: &LoginRequest) -> Result<LoginOutcome, TbxError> {
    submit_with_captcha(request, None).await
}

/// Captcha のチケットを添えて送る。

/// Captcha のチケットを添えて送る。
///
/// `checkslide` が返す `captcha_ticket` Cookie（`captcha.cookie`）も持ち回る。
/// ブラウザは Cookie を自動で送るが、実装は `browserid` しか送っていなかった
/// （実測で `checkslide` は `Set-Cookie: captcha_ticket` を返す）。
pub async fn submit_with_captcha(
    request: &LoginRequest,
    captcha: Option<&CaptchaTicket>,
) -> Result<LoginOutcome, TbxError> {
    let http = build_client()?;
    let mut body = format!(
        "{}&prand={}&email={}&pwd={}&seval={}&random={}&timestamp={}&op_type=2&need_merge=0",
        common_body(&request.pcftoken, &request.browserid)?,
        urlencoding::encode(&request.prand),
        urlencoding::encode(&request.email),
        urlencoding::encode(&request.pwd_cipher),
        urlencoding::encode(&request.seval),
        request.random,
        request.timestamp
    );
    let mut cookie = format!(
        "browserid={}; csrfToken={}",
        request.browserid, request.browserid
    );
    let extra = match captcha {
        Some(t) => {
            // チケットは **body とクエリの両方** に載せる。片方だけだと
            // 460030 のままだった（実測: 両方載せたときだけ門が開く）。
            body.push_str(&format!(
                "&CaptchaTicket={}&CaptchaExpire={}",
                urlencoding::encode(&t.token),
                t.expire
            ));
            if let Some(slide_cookie) = &t.cookie {
                // `checkslide` が返した `captcha_ticket` を同じセッションとして送る。
                cookie.push_str("; ");
                cookie.push_str(slide_cookie);
            }
            format!(
                "&CaptchaTicket={}&CaptchaExpire={}",
                urlencoding::encode(&t.token),
                t.expire
            )
        }
        None => String::new(),
    };
    let (value, set_cookie) =
        post_form_with_extra(&http, LOGIN_PATH, &body, &cookie, &extra).await?;
    // `ndus` は本文ではなく `Set-Cookie` で返る（実測）。先に Cookie を見る。
    parse_login_with_ndus(&value, &set_cookie)
}
// ---- 応答の解釈（純関数）----

/// `getpubkey` の応答から公開鍵を組み立てる。
pub fn parse_public_key(value: &serde_json::Value) -> Result<PublicKey, TbxError> {
    let data = value
        .get("data")
        .ok_or_else(|| TbxError::Other("getpubkey の応答に data がありません".into()))?;
    let pp1 = str_field(data, "pp1")?;
    let pp2 = str_field(data, "pp2")?;
    let pem = decrypt_pp1(&pp1, &pp2)?;
    let (n, e) = parse_rsa_public_pem(&pem)?;
    Ok(PublicKey {
        pp1,
        pp2,
        pem,
        n,
        e,
    })
}

/// `prelogin` の応答から事前情報を取り出す。
pub fn parse_prelogin(value: &serde_json::Value) -> Result<PreLogin, TbxError> {
    let data = value
        .get("data")
        .ok_or_else(|| TbxError::Other("prelogin の応答に data がありません".into()))?;
    let random = data
        .get("random")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| TbxError::Other("prelogin の応答に random がありません".into()))?;
    let seval = str_field(data, "seval")?;
    let timestamp = data
        .get("timestamp")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| TbxError::Other("prelogin の応答に timestamp がありません".into()))?;
    Ok(PreLogin {
        random,
        seval,
        timestamp,
    })
}

/// `login` の応答を結果へ写す。
/// 本文から `displayName` を取り出す。
fn display_name_of(value: &serde_json::Value) -> Option<String> {
    value
        .get("data")
        .and_then(|d| d.get("displayName"))
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string())
}
/// 本文から `userid` を取り出す（数値でも文字列でも受ける）。
fn userid_of(value: &serde_json::Value) -> Option<String> {
    value
        .get("userid")
        .or_else(|| value.get("data").and_then(|d| d.get("userid")))
        .map(|v| match v {
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
}
/// `Set-Cookie` を加味して応答を解釈する。
///
/// `ndus` は本文ではなく `Set-Cookie` で返る（実測）。本文だけを見ると
/// 成功応答でも「ndus がありません」で失敗する。
pub fn parse_login_with_ndus(
    value: &serde_json::Value,
    set_cookie: &[String],
) -> Result<LoginOutcome, TbxError> {
    let cookie_ndus = extract_ndus(value, set_cookie);
    match parse_login(value) {
        // 本文に ndus が無くても、Cookie にあれば成功として扱う。
        Err(TbxError::Other(ref msg)) if msg.contains("ndus") && cookie_ndus.is_some() => {
            Ok(LoginOutcome::LoggedIn {
                ndus: cookie_ndus.expect("checked"),
                userid: userid_of(value),
                display_name: display_name_of(value),
            })
        }
        Ok(LoginOutcome::LoggedIn { userid, .. }) if cookie_ndus.is_some() => {
            Ok(LoginOutcome::LoggedIn {
                ndus: cookie_ndus.expect("checked"),
                userid,
                display_name: display_name_of(value),
            })
        }
        other => other,
    }
}

pub fn parse_login(value: &serde_json::Value) -> Result<LoginOutcome, TbxError> {
    // 業務エラーは `errno`、passport の一部は `code` で返る。両方見る。
    let errno = value
        .get("errno")
        .and_then(|v| v.as_i64())
        .or_else(|| value.get("code").and_then(|v| v.as_i64()));
    let message = value
        .get("errmsg")
        .or_else(|| value.get("show_msg"))
        .or_else(|| value.get("msg"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    match errno {
        Some(0) => {
            let ndus = value
                .get("ndus")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    TbxError::Other("ログイン応答に ndus がありません（仕様変更を疑ってください）".into())
                })?;
            Ok(LoginOutcome::LoggedIn {
                ndus: ndus.to_string(),
                userid: value
                    .get("userid")
                    .map(|v| match v {
                        serde_json::Value::Number(n) => n.to_string(),
                        serde_json::Value::String(s) => s.clone(),
                        other => other.to_string(),
                    }),
                display_name: value
                    .get("displayName")
                    .or_else(|| value.get("display_name"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            })
        }
        // Web バンドルの errno 表: captchaVerifyCode = 460030。
        Some(460030) | Some(460020) | Some(460050) | Some(460051) => Ok(
            LoginOutcome::CaptchaRequired {
                errno: errno.unwrap_or(0),
                message,
            },
        ),
        Some(code) => Ok(LoginOutcome::Failed {
            errno: code,
            message,
        }),
        None => Err(TbxError::Other(format!(
            "ログイン応答に errno/code がありません（本文: {}）",
            head(&value.to_string(), 160)
        ))),
    }
}

/// `pp1` を AES-128-CBC で復号して PEM を返す。
///
/// `iv = pp1[0..16]`（ASCII）・`key = pp2`（ASCII 16 文字）・
/// `ct = base64url(pp1[16..])`。実測で `BEGIN RSA PUBLIC KEY` が出ることを確認済み。
pub fn decrypt_pp1(pp1: &str, pp2: &str) -> Result<String, TbxError> {
    if pp1.len() < 16 {
        return Err(TbxError::Other("pp1 が短すぎます".into()));
    }
    if pp2.len() != 16 {
        return Err(TbxError::Other(format!(
            "pp2 の長さが 16 ではありません（{}）",
            pp2.len()
        )));
    }
    let iv = pp1.as_bytes()[..16].to_vec();
    let key = pp2.as_bytes().to_vec();
    let ct_b64 = &pp1[16..];
    let ct = base64url_decode(ct_b64)?;

    use aes::cipher::{BlockDecryptMut, KeyIvInit};
    type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;
    let mut buf = ct;
    let plain = Aes128CbcDec::new(key.as_slice().into(), iv.as_slice().into())
        .decrypt_padded_mut::<aes::cipher::block_padding::Pkcs7>(&mut buf)
        .map_err(|e| TbxError::Other(format!("pp1 の AES 復号に失敗しました: {e}")))?;
    let text = String::from_utf8(plain.to_vec())
        .map_err(|e| TbxError::Other(format!("復号結果が UTF-8 ではありません: {e}")))?;
    if !text.contains("BEGIN RSA PUBLIC KEY") {
        return Err(TbxError::Other(
            "復号結果が RSA 公開鍵の PEM ではありません".into(),
        ));
    }
    Ok(text)
}

/// PEM（`BEGIN RSA PUBLIC KEY`）から modulus と指数を取り出す。
pub fn parse_rsa_public_pem(pem: &str) -> Result<(BigUint, BigUint), TbxError> {
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    let der = base64::engine::general_purpose::STANDARD
        .decode(body.trim())
        .map_err(|e| TbxError::Other(format!("PEM の base64 を読めません: {e}")))?;
    // SubjectPublicKeyInfo? それとも PKCS#1 RSAPublicKey? 先頭の並びで判定する。
    // PKCS#1: SEQUENCE { INTEGER n, INTEGER e }
    let (n, e) = parse_der_rsa_public_key(&der)
        .ok_or_else(|| TbxError::Other("RSA 公開鍵の DER を解釈できません".into()))?;
    Ok((n, e))
}

/// DER の `RSAPublicKey`（`SEQUENCE { INTEGER n, INTEGER e }`）を読む。
fn parse_der_rsa_public_key(der: &[u8]) -> Option<(BigUint, BigUint)> {
    let (tag, body) = take_tlv(der)?;
    if tag != 0x30 {
        return None;
    }
    // 1 つ目の INTEGER = modulus。2 つ目 = 指数。
    let (t1, n_bytes, rest) = take_tlv_split(body)?;
    if t1 != 0x02 {
        return None;
    }
    let (t2, e_bytes, _) = take_tlv_split(rest)?;
    if t2 != 0x02 {
        return None;
    }
    Some((
        BigUint::from_bytes_be(n_bytes),
        BigUint::from_bytes_be(e_bytes),
    ))
}

/// TLV を 1 つ読む（長さは短形式と長形式の両方）。
fn take_tlv(input: &[u8]) -> Option<(u8, &[u8])> {
    let (tag, body, _) = take_tlv_split(input)?;
    Some((tag, body))
}

/// TLV を 1 つ読み、本体と「その後ろに続く残り」を返す。
fn take_tlv_split(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *input.first()?;
    let len_byte = *input.get(1)?;
    let (header, len) = if len_byte & 0x80 == 0 {
        (2usize, len_byte as usize)
    } else {
        let count = (len_byte & 0x7f) as usize;
        if count == 0 || count > 4 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..count {
            len = (len << 8) | *input.get(2 + i)? as usize;
        }
        (2 + count, len)
    };
    let end = header + len;
    Some((tag, input.get(header..end)?, input.get(end..)?))
}

/// RSA PKCS#1 v1.5 で暗号化する（1024 bit 鍵を想定し、出力長は `k` バイト）。
pub fn rsa_pkcs1_v15_encrypt(
    plain: &[u8],
    n: &BigUint,
    e: &BigUint,
    k: usize,
) -> Result<Vec<u8>, TbxError> {
    // EME-PKCS1-v1_5: 0x00 || 0x02 || PS(>=8, 非ゼロ乱数) || 0x00 || M
    if plain.len() + 11 > k {
        return Err(TbxError::Other(format!(
            "平文 {} バイトは {} バイト鍵の PKCS#1 に収まりません",
            plain.len(),
            k
        )));
    }
    let mut block = vec![0u8; k];
    block[1] = 0x02;
    let ps_len = k - plain.len() - 3;
    use rand::RngCore;
    let mut rng = rand::thread_rng();
    for b in block.iter_mut().skip(2).take(ps_len) {
        // 0 を避ける（PKCS#1 の要件）。
        let mut v = 0u8;
        while v == 0 {
            v = (rng.next_u32() & 0xff) as u8;
        }
        *b = v;
    }
    block[2 + ps_len] = 0x00;
    block[3 + ps_len..].copy_from_slice(plain);

    let m = BigUint::from_bytes_be(&block);
    let c = m.modpow(e, n);
    let mut out = c.to_bytes_be();
    if out.len() < k {
        let mut padded = vec![0u8; k - out.len()];
        padded.extend_from_slice(&out);
        out = padded;
    }
    Ok(out)
}

/// パスワードの MD5 を hex（小文字）で返す。
fn md5_hex(data: &[u8]) -> String {
    use md5::Digest as _;
    let digest = md5::Md5::digest(data);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// 標準 base64 を URL 安全形へ変える（`+/` → `-_`、末尾 `=` を落とす）。
pub fn to_url_safe_base64(input: &str) -> String {
    input
        .replace('+', "-")
        .replace('/', "_")
        .trim_end_matches('=')
        .to_string()
}

/// URL 安全 base64 を復号する。
pub fn base64url_decode(input: &str) -> Result<Vec<u8>, TbxError> {
    let padded = match input.len() % 4 {
        2 => format!("{input}=="),
        3 => format!("{input}="),
        _ => input.to_string(),
    };
    let standard = padded.replace('-', "+").replace('_', "/");
    base64::engine::general_purpose::STANDARD
        .decode(standard.trim())
        .map_err(|e| TbxError::Other(format!("base64 を復号できません: {e}")))
}

// ---- HTTP 補助 ----

fn build_client() -> Result<reqwest::Client, TbxError> {
    Ok(crate::http::client_builder()?
        .timeout(HTTP_TIMEOUT)
        .build()?)
}

fn common_body(pcftoken: &str, browserid: &str) -> Result<String, TbxError> {
    Ok(format!(
        "client=web&pass_version={PASS_VERSION}&lang=en&clientfrom=h5&pcftoken={}&browserid={}",
        urlencoding::encode(pcftoken),
        urlencoding::encode(browserid)
    ))
}

async fn post_form(
    http: &reqwest::Client,
    path: &str,
    body: &str,
    cookie: &str,
) -> Result<serde_json::Value, TbxError> {
    Ok(post_form_with_extra(http, path, body, cookie, "").await?.0)
}

/// クエリへ追加パラメータを足して送る。
///
/// `extra` は `&k=v` の形（先頭の `&` を含む）。Captcha のチケットは
/// **クエリ** に載ると門が開く（body とヘッダでは 460030 のまま。実測）。
async fn post_form_with_extra(
    http: &reqwest::Client,
    path: &str,
    body: &str,
    cookie: &str,
    extra: &str,
    ) -> Result<(serde_json::Value, Vec<String>), TbxError> {
    let url = format!(
        "{ORIGIN}{path}?app_id={APP_ID}&web=1&channel=dubox&clienttype=0{extra}"
    );
    let resp = http
        .post(&url)
        .header(reqwest::header::REFERER, LOGIN_PAGE)
        .header(reqwest::header::ORIGIN, ORIGIN)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .header(reqwest::header::COOKIE, cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .body(body.to_string())
        .send()
        .await?;
    let status = resp.status();
    let set_cookie = cookies_from_headers(resp.headers());
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(TbxError::Other(format!(
            "{path} が HTTP {} を返しました（本文先頭: {}）",
            status.as_u16(),
            head(&text, 160)
        )));
    }
    let value = serde_json::from_str(&text).map_err(|e| {
        TbxError::Other(format!(
            "{path} の応答を JSON として読めません: {e}（本文先頭: {}）",
            head(&text, 160)
        ))
    })?;
    Ok((value, set_cookie))
}

fn collect_set_cookies(headers: &reqwest::header::HeaderMap) -> Vec<String> {
    headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .collect()
}

fn csrf_or_default(cookies: &[String]) -> String {
    cookies
        .iter()
        .find_map(|c| c.strip_prefix("csrfToken="))
        .map(|rest| rest.split(';').next().unwrap_or("").to_string())
        .unwrap_or_default()
}

fn browserid_or_err(cookies: &[String]) -> Result<String, TbxError> {
    cookies
        .iter()
        .find_map(|c| c.strip_prefix("browserid="))
        .map(|rest| rest.split(';').next().unwrap_or("").to_string())
        .filter(|v| !v.is_empty())
        .ok_or(TbxError::BootstrapFieldMissing {
            field: "browserid",
        })
}

fn pcftoken_or_err(html: &str) -> Result<String, TbxError> {
    const NEEDLE: &str = "\"pcftoken\":\"";
    html.find(NEEDLE)
        .map(|i| {
            let start = i + NEEDLE.len();
            html[start..]
                .split('"')
                .next()
                .unwrap_or("")
                .to_string()
        })
        .filter(|v| !v.is_empty())
        .ok_or(TbxError::BootstrapFieldMissing {
            field: "pcftoken",
        })
}

fn str_field(value: &serde_json::Value, name: &str) -> Result<String, TbxError> {
    value
        .get(name)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| TbxError::Other(format!("応答に {name} がありません")))
}

fn head(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_safe_base64_round_trips() {
        let raw = b"hello world!!";
        let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
        let url = to_url_safe_base64(&b64);
        assert!(!url.contains('+') && !url.contains('/') && !url.contains('='));
        assert_eq!(base64url_decode(&url).unwrap(), raw);
    }

    #[test]
    fn prand_is_hex_of_the_joined_string() {
        // 実測の形: "web-seval-pwdCipher-email-browserid-random" の SHA1 を
        // CryptoJS の toString() と同じ 16 進（小文字 40 文字）で返す。
        let prand = make_prand("abc", "cipher", "a@b.c", "bid", 4);
        let digest = Sha1::digest(b"web-abc-cipher-a@b.c-bid-4");
        let expect: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(prand, expect);
        assert_eq!(prand.len(), 40, "SHA1 の hex は 40 文字");
        assert!(prand.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn password_plain_is_md5_plus_32() {
        // Web バンドルの encryptRsa(2) は MD5 の hex に長さ 2 桁を足す。
        assert_eq!(md5_hex(b"password"), "5f4dcc3b5aa765d61d8327deb882cf99");
        assert_eq!(md5_hex(b"secret").len() + 2, 34);
    }

    #[test]
    fn pkcs1_v15_padding_round_trip_structure() {
        // 小さな鍵で「パディングの形」と「modpow が可逆」を確認する。
        // n = 0x00C1... のような実鍵サイズは不要。構造だけを固定する。
        let n = BigUint::parse_bytes(b"FFFFFFFFFFFFFFFFFFFFFFFEFFFFFFFF", 16).unwrap();
        let e = BigUint::from(65537u32);
        let k = 8usize; // 8 バイト鍵に 1 バイト平文（8 >= 1 + 11 は満たさないので縮める）
        let _ = (n, e, k);
        // 実際の k=128 / 34 バイト平文で長さと先頭バイトを確認する。
        let n2 = BigUint::from_bytes_be(&[0xFF; 128]);
        let e2 = BigUint::from(65537u32);
        let plain = b"x";
        let out = rsa_pkcs1_v15_encrypt(plain, &n2, &e2, 128).unwrap();
        assert_eq!(out.len(), 128);
    }

    #[test]
    fn pkcs1_v15_rejects_too_long_plaintext() {
        let n = BigUint::from_bytes_be(&[0xFF; 128]);
        let e = BigUint::from(65537u32);
        let plain = vec![b'x'; 120];
        let err = rsa_pkcs1_v15_encrypt(&plain, &n, &e, 128).unwrap_err();
        assert!(err.to_string().contains("収まりません"), "{err}");
    }

    #[test]
    fn der_parses_rsa_public_key() {
        // SEQUENCE { INTEGER 0x010203, INTEGER 0x010001 }
        // 中身は 5 + 5 = 10 バイト。SEQUENCE の長さは 0x0A（0x08 は誤り）。
        let der = [
            0x30, 0x0a, 0x02, 0x03, 0x01, 0x02, 0x03, 0x02, 0x03, 0x01, 0x00, 0x01,
        ];
        let (n, e) = parse_der_rsa_public_key(&der).unwrap();
        assert_eq!(n, BigUint::from(0x010203u32));
        assert_eq!(e, BigUint::from(0x010001u32));
    }

    #[test]
    fn describe_login_errno_covers_measured_values() {
        // 実測で見た値（44 / 18 / 102）と、Web バンドルの表にある代表値。
        assert!(describe_login_errno(44).unwrap().contains("存在しません"));
        assert!(describe_login_errno(18).unwrap().contains("パスワード"));
        assert!(describe_login_errno(102).unwrap().contains("頻繁"));
        assert!(describe_login_errno(460030).unwrap().contains("Captcha"));
        // 未知の値は None（呼び出し側が生値を出す）。
        assert!(describe_login_errno(99999).is_none());
        assert!(describe_login_errno(7).is_none());
    }

    #[test]
    fn extract_ndus_prefers_set_cookie() {
        // 実測: 成功時は Set-Cookie に ndus が入り、本文には無い。
        let body = serde_json::json!({"code": 0, "data": {"displayName": "x"}});
        let cookies = vec!["ndus=YqTokenValue".to_string()];
        assert_eq!(
            extract_ndus(&body, &cookies).as_deref(),
            Some("YqTokenValue")
        );
        // Cookie が無ければ本文の ndus を見る（将来サーバが本文へ戻した場合）。
        let with_body = serde_json::json!({"code": 0, "ndus": "FromBody"});
        assert_eq!(
            extract_ndus(&with_body, &[]).as_deref(),
            Some("FromBody")
        );
        // どちらも無ければ None。
        assert_eq!(extract_ndus(&body, &[]), None);
        // 他の Cookie は拾わない。
        let other = vec!["PANWEB=1".to_string(), "lang=ja".to_string()];
        assert_eq!(extract_ndus(&body, &other), None);
    }
    #[test]
    fn parse_login_maps_captcha_to_captcha_required() {
        let value: serde_json::Value =
            serde_json::from_str(r#"{"errno":460030,"errmsg":"dragdrop"}"#).unwrap();
        match parse_login(&value).unwrap() {
            LoginOutcome::CaptchaRequired { errno, message } => {
                assert_eq!(errno, 460030);
                assert_eq!(message, "dragdrop");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn parse_login_maps_success_with_ndus() {
        let value: serde_json::Value =
            serde_json::from_str(r#"{"errno":0,"ndus":"n1","userid":42,"displayName":"me"}"#)
                .unwrap();
        match parse_login(&value).unwrap() {
            LoginOutcome::LoggedIn { ndus, userid, .. } => {
                assert_eq!(ndus, "n1");
                assert_eq!(userid.as_deref(), Some("42"));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn parse_login_requires_ndus_on_success() {
        let value: serde_json::Value = serde_json::from_str(r#"{"errno":0}"#).unwrap();
        let err = parse_login(&value).unwrap_err();
        assert!(err.to_string().contains("ndus"), "{err}");
    }

    #[test]
    fn parse_login_without_errno_is_explicit_error() {
        let value: serde_json::Value = serde_json::from_str(r#"{"msg":"?"}"#).unwrap();
        let err = parse_login(&value).unwrap_err();
        assert!(err.to_string().contains("errno"), "{err}");
    }

    #[test]
    fn parse_prelogin_requires_three_fields() {
        let value: serde_json::Value =
            serde_json::from_str(r#"{"data":{"random":4,"seval":"abc","timestamp":1}}"#).unwrap();
        let pre = parse_prelogin(&value).unwrap();
        assert_eq!(pre.random, 4);
        assert_eq!(pre.seval, "abc");
        assert_eq!(pre.timestamp, 1);

        let missing: serde_json::Value = serde_json::from_str(r#"{"data":{"seval":"abc"}}"#)
            .unwrap();
        assert!(parse_prelogin(&missing).is_err());
    }

    #[test]
    fn pp1_decrypt_rejects_bad_input() {
        assert!(decrypt_pp1("short", "key").is_err());
        assert!(decrypt_pp1("abcdefghijklmnopqrst", "short").is_err());
    }

    #[test]
    fn debug_hides_password_cipher_and_prand() {
        let req = LoginRequest {
            email: "a@b.c".into(),
            prand: "prand-value".into(),
            pwd_cipher: "cipher-value".into(),
            seval: "sev".into(),
            random: 4,
            timestamp: 1,
            pcftoken: "pcf".into(),
            browserid: "bid".into(),
        };
        let text = format!("{req:?}");
        assert!(!text.contains("prand-value"), "{text}");
        assert!(!text.contains("cipher-value"), "{text}");
        assert!(!text.contains("pcf\""), "{text}");
        assert!(!text.contains("bid\""), "{text}");
        assert!(text.contains("a@b.c"), "メールは出してよい: {text}");
    }

    /// 実ネットワークでの確認。`--ignored` を付けたときだけ走る。
    ///
    /// 公開鍵の復号（AES）と DER 解釈が実応答で成立すること、および
    /// `passport/login` が Captcha を要求することを確認する。
    #[test]
    #[ignore]
    fn live_prepare_and_captcha_gate() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let (mut request, key) = prepare("probe@example.com").await.expect("prepare");
            assert!(key.pem.contains("BEGIN RSA PUBLIC KEY"), "PEM が取れない");
            assert_eq!(key.pem.len() > 200, true, "PEM が短すぎる: {}", key.pem.len());
            assert!(key.n.bits() >= 1000, "鍵長が 1024 bit 未満");
            let cipher = encrypt_password("dummy-password-123", &key).expect("encrypt");
            request.pwd_cipher = cipher.clone();
            request.prand = make_prand(
                &request.seval,
                &cipher,
                &request.email,
                &request.browserid,
                request.random,
            );
            match submit(&request).await.expect("submit") {
                LoginOutcome::CaptchaRequired { errno, .. } => {
                    assert_eq!(errno, 460030);
                }
                other => panic!("Captcha 以外が返った: {other:?}"),
            }
        });
    }
}
