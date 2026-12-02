//! メールアドレス + パスワードの直接ログイン。
//!
//! Captcha を解かない限り ID/パスワードの経路は進めないため、要求を組み立てる段階までを実装する。

use std::time::Duration;

use base64::Engine;
use num_bigint::BigUint;
use sha1::{Digest, Sha1};

use crate::error::TbxError;


/// ログイン画面（`pcftoken` と `browserid` の取得元）。
pub const LOGIN_PAGE: &str = "https://www.terabox.com/login";
pub const PUBKEY_PATH: &str = "/passport/getpubkey";
pub const PRELOGIN_PATH: &str = "/passport/prelogin";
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

/// `Debug` はパスワード暗号文と `prand` を伏せる（ログへ流さない）。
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


/// ログインの `errno` を日本語の説明にする（未知の値は `None`）。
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
        // ログインを連続で送ると 102（hit extra）で弾かれる。待つしかない。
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

/// ログイン画面から `pcftoken` と `browserid` を取り、公開鍵と事前情報を得る（実ネットワークへ出る）。
pub async fn prepare(email: &str) -> Result<(LoginRequest, PublicKey), TbxError> {
    let http = build_client()?;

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

    let key_value = post_form(&http, PUBKEY_PATH, &common_body(&pcftoken, &browserid)?, &cookie_header).await?;
    let key = parse_public_key(&key_value)?;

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

/// `prand` を計算する。SHA1 の hex（小文字 40 文字）で、base64url にすると `code 2` になる。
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
/// 平文は `md5hex + "32"` で、結果は base64url（`=` は残す）。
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
    /// `checkslide` が返した `captcha_ticket=値`。ブラウザは Cookie を自動で持ち回るため、ログインへの結び付けに要る。
    pub cookie: Option<String>,
}

/// Captcha を解いてチケットを取る（多くても 3 回で諦める）。
pub async fn solve_captcha(browserid: &str) -> Result<CaptchaTicket, TbxError> {
    let (token, expire, cookie) =
        crate::captcha::live_ticket_for_with_relation(browserid, "").await?;
    Ok(CaptchaTicket {
        token,
        expire,
        cookie,
    })
}

/// `ndus` は本文ではなく `Set-Cookie` で返るので、Cookie を先に読み、無ければ本文を見る。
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

/// 要求を送る（`errno 460030` は `CaptchaRequired` として返る）。
pub async fn submit(request: &LoginRequest) -> Result<LoginOutcome, TbxError> {
    submit_with_captcha(request, None).await
}

/// Captcha のチケットを添えて送る（`captcha_ticket` Cookie も持ち回る）。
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
            // チケットは body とクエリの両方に載せる（片方だけでは 460030 のままだった）。
            body.push_str(&format!(
                "&CaptchaTicket={}&CaptchaExpire={}",
                urlencoding::encode(&t.token),
                t.expire
            ));
            if let Some(slide_cookie) = &t.cookie {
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
/// `ndus` が本文に無くても `Set-Cookie` にあれば成功として扱う。
pub fn parse_login_with_ndus(
    value: &serde_json::Value,
    set_cookie: &[String],
) -> Result<LoginOutcome, TbxError> {
    let cookie_ndus = extract_ndus(value, set_cookie);
    match parse_login(value) {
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

/// `pp1` を AES-128-CBC で復号して PEM を返す（`iv = pp1[0..16]`・`key = pp2`・`ct = base64url(pp1[16..])`）。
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
    // PKCS#1 の `SEQUENCE { INTEGER n, INTEGER e }` だけを受ける。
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
    // 1 つ目の INTEGER = modulus、2 つ目 = 指数。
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

/// クエリへ `&k=v` を足して送る。Captcha のチケットはクエリに載ると門が開く。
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

