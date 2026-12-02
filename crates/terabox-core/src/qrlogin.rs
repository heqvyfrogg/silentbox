//! 純 HTTP の QR ログイン（ブラウザを使わない経路）。`ndus` は `Debug` とエラー文言に出さない。

use std::fmt;
use std::io::Cursor;
use std::time::Duration;

use base64::Engine as _;
use reqwest::header::{CONTENT_TYPE, ORIGIN, REFERER, SET_COOKIE, USER_AGENT};
use reqwest::Client;
use serde_json::Value;

use crate::error::{ApiError, TbxError};
use crate::{APP_ID_WEB, DEFAULT_UA};

/// ログインページ。`pcftoken` と `browserid` の取得元。
pub const LOGIN_PAGE: &str = "https://www.terabox.com/login";

pub const QR_CREATE_PATH: &str = "/passport/qrcode/get";

pub const QR_POLL_PATH: &str = "/passport/qrcode/login";

/// `Referer` と `Origin` が無いと失敗する。
const TERABOX_ORIGIN: &str = "https://www.terabox.com";

/// QR 応答はサーバが約 25 秒ホールドするので、45 秒以上必要。
const HTTP_TIMEOUT: Duration = Duration::from_secs(60);

/// 端末描画で周囲に付ける静穏帯（モジュール数）。
const QUIET_MODULES: usize = 4;

/// QR ログインのセッション。
///
/// `poll()` は `seq` を 1 つ進めてから送る。
pub struct QrLogin {
    http: Client,
    pcftoken: String,
    browserid: String,
    uuid: String,
    seq: i64,
}

impl fmt::Debug for QrLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QrLogin")
            .field(
                "pcftoken",
                &format_args!("<redacted {} bytes>", self.pcftoken.len()),
            )
            .field(
                "browserid",
                &format_args!("<redacted {} bytes>", self.browserid.len()),
            )
            .field("uuid", &format_args!("<{} bytes>", self.uuid.len()))
            .field("seq", &self.seq)
            .finish()
    }
}

/// 発行された QR。
pub struct QrTicket {
    /// `data:image/png;base64,...` の生文字列。端末描画は [`render_data_uri`]。
    pub image_data_uri: String,
    pub uuid: String,
    /// 最初のポーリングでは +1 して送る。
    pub seq: i64,
}

impl fmt::Debug for QrTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QrTicket")
            .field(
                "image_data_uri",
                &format_args!("<data URI {} bytes>", self.image_data_uri.len()),
            )
            .field("uuid", &self.uuid)
            .field("seq", &self.seq)
            .finish()
    }
}

/// 1 回のポーリング結果。`Debug` は `ndus` を伏せる。
pub enum PollOutcome {
    /// 未スキャン（`code:39`）。継続してよい。
    Waiting,
    /// スキャン済みで端末の確認待ち（`code:0, step:0`）。
    Scanned {
        display_name: Option<String>,
        avatar_url: Option<String>,
    },
    /// ログイン成功（`code:0, step:1`）。
    LoggedIn {
        ndus: String,
        userid: Option<String>,
    },
    /// BAN（`code:61`）。
    Banned { message: String },
    Failed { code: i64, message: String },
}

impl fmt::Debug for PollOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Waiting => f.write_str("Waiting"),
            Self::Scanned {
                display_name,
                avatar_url,
            } => f
                .debug_struct("Scanned")
                .field("display_name", display_name)
                .field("avatar_url", avatar_url)
                .finish(),
            Self::LoggedIn { ndus, userid } => f
                .debug_struct("LoggedIn")
                .field("ndus", &format_args!("<redacted {} bytes>", ndus.len()))
                .field("userid", userid)
                .finish(),
            Self::Banned { message } => f.debug_struct("Banned").field("message", message).finish(),
            Self::Failed { code, message } => f
                .debug_struct("Failed")
                .field("code", code)
                .field("message", message)
                .finish(),
        }
    }
}

impl QrLogin {
    /// ログインページを読み、QR を 1 枚発行する（実ネットワークへ出る）。
    ///
    /// `browserid` や `pcftoken` が取れないときは推測で埋めずにエラーを返す。
    pub async fn start() -> Result<(QrLogin, QrTicket), TbxError> {
        let http = build_client()?;

        let resp = http.get(LOGIN_PAGE).send().await?;
        let status = resp.status();
        let set_cookies = collect_set_cookies(resp.headers());
        let html = resp.text().await?;
        if !status.is_success() {
            return Err(TbxError::Other(format!(
                "{LOGIN_PAGE} が HTTP {} を返しました（本文先頭: {}）",
                status.as_u16(),
                head(&html, 200)
            )));
        }

        let pcftoken = pcftoken_or_err(&html)?;
        let browserid = browserid_or_err(&set_cookies)?;

        let body = form_body(&[
            ("client", "web"),
            ("pass_version", "2.8"),
            ("lang", "en"),
            ("clientfrom", "h5"),
            ("pcftoken", &pcftoken),
            ("browserid", &browserid),
        ]);
        let value = post_qrcode(&http, QR_CREATE_PATH, body).await?;
        let ticket = parse_ticket(&value)?;

        let login = QrLogin {
            http,
            pcftoken,
            browserid,
            uuid: ticket.uuid.clone(),
            seq: ticket.seq,
        };
        Ok((login, ticket))
    }

    /// 1 回ポーリングする。`seq` は呼ぶたびに +1 してから送る。
    pub async fn poll(&mut self) -> Result<PollOutcome, TbxError> {
        let seq = self.bump_seq();
        let body = self.poll_body(seq);
        let value = post_qrcode(&self.http, QR_POLL_PATH, body).await?;
        poll_outcome(&value)
    }

    fn bump_seq(&mut self) -> i64 {
        self.seq += 1;
        self.seq
    }

    fn base_body(&self) -> String {
        form_body(&[
            ("client", "web"),
            ("pass_version", "2.8"),
            ("lang", "en"),
            ("clientfrom", "h5"),
            ("pcftoken", &self.pcftoken),
            ("browserid", &self.browserid),
        ])
    }

    /// ポーリング用の body。`browserid` は末尾にもう一度入る。
    fn poll_body(&self, seq: i64) -> String {
        let mut body = self.base_body();
        body.push_str(&format!(
            "&uuid={}&seq={}&step=0&browserid={}",
            urlencoding::encode(&self.uuid),
            seq,
            urlencoding::encode(&self.browserid)
        ));
        body
    }
}

/// PNG data URI を端末向けの文字列へ変換する（純関数）。
///
/// 画像から格子を導出し、`▀` で描く。前景=黒・背景=白を ANSI で明示するので暗い配色の端末でも反転しない。
pub fn render_data_uri(data_uri: &str) -> Result<String, TbxError> {
    let bytes = decode_data_uri(data_uri)?;
    let (width, height, luminance) = decode_png_luminance(&bytes)?;
    let grid = derive_grid(width, height, &luminance)?;
    Ok(render_grid(&grid))
}

fn build_client() -> Result<Client, TbxError> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        USER_AGENT,
        reqwest::header::HeaderValue::from_str(DEFAULT_UA)
            .map_err(|e| TbxError::Other(format!("User-Agent が不正です: {e}")))?,
    );
    let http = crate::http::client_builder()?
        .default_headers(headers)
        .timeout(HTTP_TIMEOUT)
        .build()?;
    Ok(http)
}

/// クエリ付き URL を組み立てる。値はすべて固定文字列なのでエスケープ不要。
fn qrcode_url(path: &str) -> String {
    format!(
        "{}{}?app_id={}&web=1&channel=dubox&clienttype=0",
        TERABOX_ORIGIN, path, APP_ID_WEB
    )
}

/// `a=1&b=2` 形式の body を組み立てる。値は `urlencoding` で素直に逃がす。
fn form_body(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn post_qrcode(http: &Client, path: &str, body: String) -> Result<Value, TbxError> {
    let resp = http
        .post(qrcode_url(path))
        .header(REFERER, LOGIN_PAGE)
        .header(ORIGIN, TERABOX_ORIGIN)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(TbxError::Other(format!(
            "{path} が HTTP {} を返しました（本文先頭: {}）",
            status.as_u16(),
            head(&text, 200)
        )));
    }
    serde_json::from_str::<Value>(&text).map_err(|e| {
        TbxError::Other(format!(
            "{path} の応答を JSON として読めません: {e}（本文先頭: {}）",
            head(&text, 200)
        ))
    })
}

/// `Set-Cookie` を複数ヘッダ対応で集める（`get_all` は 1 ヘッダに畳まれるため）。
fn collect_set_cookies(headers: &reqwest::header::HeaderMap) -> Vec<String> {
    headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .collect()
}

fn head(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// ログインページ HTML から `pcftoken` を取り出す。
///
/// 正規表現クレートが無いので素朴に探索し、引用符で囲まれていない出現（`pcftokenUrl` など）は飛ばす。
fn parse_pcftoken(html: &str) -> Option<String> {
    const NEEDLE: &str = "pcftoken";
    let mut from = 0usize;
    while let Some(rel) = html[from..].find(NEEDLE) {
        let idx = from + rel;
        let after_key = idx + NEEDLE.len();
        from = after_key;
        let mut rest = html[after_key..].trim_start();
        // キー名を閉じる引用符（`"pcftoken":"` 形式）。
        if let Some(stripped) = rest.strip_prefix('"') {
            rest = stripped.trim_start();
        }
        let Some(after_colon) = rest.strip_prefix(':') else {
            continue;
        };
        let Some(quoted) = after_colon.trim_start().strip_prefix('"') else {
            continue;
        };
        let Some(end) = quoted.find('"') else {
            return None;
        };
        let value = &quoted[..end];
        // 値は 16 文字以上の英数字。`%` や空白を含むものは別物として捨てる。
        if value.len() >= 16 && value.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Some(value.to_string());
        }
    }
    None
}

/// `pcftoken` が無ければ明示エラーにする。
fn pcftoken_or_err(html: &str) -> Result<String, TbxError> {
    parse_pcftoken(html).ok_or(TbxError::BootstrapFieldMissing { field: "pcftoken" })
}

/// `Set-Cookie` 文字列群から指定名の Cookie 値を取り出す（先頭の `name=value` だけを見る）。
///
/// HTTP の Cookie 名は大文字小文字を区別する。
fn cookie_value(set_cookies: &[String], name: &str) -> Option<String> {
    for header in set_cookies {
        for part in header.split(';') {
            let trimmed = part.trim();
            let Some((key, value)) = trimmed.split_once('=') else {
                continue;
            };
            if key.trim() == name && !value.trim().is_empty() {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

fn browserid_or_err(set_cookies: &[String]) -> Result<String, TbxError> {
    cookie_value(set_cookies, "browserid").ok_or_else(|| {
        TbxError::Other(
            "ログインページの Set-Cookie に browserid がありません（Cookie 発行の変更を疑ってください）"
                .into(),
        )
    })
}

/// QR 発行応答を検査し、`QrTicket` にする。欠けたフィールドは埋めない。
fn parse_ticket(value: &Value) -> Result<QrTicket, TbxError> {
    let code = value.get("code").and_then(Value::as_i64).ok_or_else(|| {
        TbxError::Other(
            "QR 発行応答に数値の code がありません（応答形式の変更を疑ってください）".into(),
        )
    })?;
    if code != 0 {
        return Err(TbxError::Api(ApiError {
            endpoint: QR_CREATE_PATH.to_string(),
            errno: code,
            message: server_message(value),
            request_id: request_id(value),
        }));
    }
    let data = value.get("data").ok_or_else(|| {
        TbxError::Other("QR 発行応答に data がありません（応答形式の変更を疑ってください）".into())
    })?;
    let image_data_uri = data
        .get("qrcode")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            TbxError::Other("QR 発行応答に data.qrcode がありません（空でない文字列が必要）".into())
        })?;
    let uuid = data
        .get("uuid")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| TbxError::Other("QR 発行応答に data.uuid がありません".into()))?;
    let seq = data
        .get("seq")
        .and_then(Value::as_i64)
        .ok_or_else(|| TbxError::Other("QR 発行応答に数値の data.seq がありません".into()))?;
    Ok(QrTicket {
        image_data_uri: image_data_uri.to_string(),
        uuid: uuid.to_string(),
        seq,
    })
}

/// ポーリング応答を `PollOutcome` へ写像する。
///
/// 未知の `code` / `step` は既知の段階へ丸めない。
fn poll_outcome(value: &Value) -> Result<PollOutcome, TbxError> {
    let code = value.get("code").and_then(Value::as_i64).ok_or_else(|| {
        TbxError::Other(
            "QR ログイン応答に数値の code がありません（応答形式の変更を疑ってください）".into(),
        )
    })?;
    let message = server_message(value);

    match code {
        39 => Ok(PollOutcome::Waiting),
        61 => Ok(PollOutcome::Banned {
            message: message.unwrap_or_else(|| "サーバが BAN を返しました（code 61）".to_string()),
        }),
        0 => {
            let step = lookup(value, "step")
                .and_then(Value::as_i64)
                .ok_or_else(|| {
                    TbxError::Other(
                    "QR ログイン応答に数値の step がありません（code 0 の意味を決められません）"
                        .into(),
                )
                })?;
            match step {
                0 => Ok(PollOutcome::Scanned {
                    display_name: lookup(value, "uname").and_then(scalar_string),
                    avatar_url: lookup(value, "avatar_url").and_then(scalar_string),
                }),
                1 => {
                    let ndus = lookup(value, "ndus")
                        .and_then(scalar_string)
                        .ok_or_else(|| {
                            TbxError::Other(
                                "ログイン成功応答に ndus がありません（推測で補わない）".into(),
                            )
                        })?;
                    Ok(PollOutcome::LoggedIn {
                        ndus,
                        userid: lookup(value, "userid").and_then(scalar_string),
                    })
                }
                other => Ok(PollOutcome::Failed {
                    code: 0,
                    message: format!("未知の step {other} を返しました（未分類）"),
                }),
            }
        }
        other => Ok(PollOutcome::Failed {
            code: other,
            message: message.unwrap_or_else(|| format!("未分類の code {other} を返しました")),
        }),
    }
}

/// トップレベル優先でキーを探し、無ければ `data` 配下を見る（値の推測・補完はしない）。
fn lookup<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value
        .get(key)
        .or_else(|| value.get("data").and_then(|d| d.get(key)))
}

fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn server_message(value: &Value) -> Option<String> {
    value
        .get("msg")
        .or_else(|| value.get("errmsg"))
        .or_else(|| value.get("message"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn request_id(value: &Value) -> Option<String> {
    value
        .get("logid")
        .or_else(|| value.get("request_id"))
        .and_then(scalar_string)
}

/// `data:image/png;base64,...` を PNG バイト列にする。
fn decode_data_uri(data_uri: &str) -> Result<Vec<u8>, TbxError> {
    let trimmed = data_uri.trim();
    let comma = trimmed
        .find(',')
        .ok_or_else(|| TbxError::Other("QR の data URI に ',' がありません".into()))?;
    let meta = &trimmed[..comma];
    if !meta.starts_with("data:") {
        return Err(TbxError::Other(
            "QR の画像が data URI 形式ではありません".into(),
        ));
    }
    if !meta.contains(";base64") {
        return Err(TbxError::Other(
            "QR の data URI が base64 ではありません".into(),
        ));
    }
    let payload: String = trimmed[comma + 1..]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&payload))
        .map_err(|e| {
            TbxError::Other(format!(
                "QR の data URI を base64 として復号できません: {e}"
            ))
        })?;
    if bytes.is_empty() {
        return Err(TbxError::Other("QR の data URI が空です".into()));
    }
    // 拡張子ではなくバイト列で PNG を確認する。
    if !bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Err(TbxError::Other(
            "QR の画像が PNG ではありません（マジックバイト不一致）".into(),
        ));
    }
    Ok(bytes)
}

/// PNG を復号し、白背景に合成した輝度（0..=255）を返す。
fn decode_png_luminance(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), TbxError> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    // 8bit 化（16bit は縮小、パレットは展開）し、透過をアルファとして受け取る。
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .map_err(|e| TbxError::Other(format!("QR 画像を PNG として読めません: {e}")))?;
    let buffer_size = reader.output_buffer_size().ok_or_else(|| {
        TbxError::Other("QR 画像の出力サイズを PNG デコーダが返しませんでした".into())
    })?;
    let mut buffer = vec![0u8; buffer_size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|e| TbxError::Other(format!("QR 画像の画素を読めません: {e}")))?;

    if info.bit_depth != png::BitDepth::Eight {
        return Err(TbxError::Other(format!(
            "QR 画像のビット深度が 8bit ではありません（{:?}）",
            info.bit_depth
        )));
    }
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1usize,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => {
            return Err(TbxError::Other(format!(
                "QR 画像の色形式を扱えません（{:?}）",
                other
            )))
        }
    };
    let width = info.width as usize;
    let height = info.height as usize;
    let line_size = info.line_size;
    if width == 0 || height == 0 || line_size < width * channels {
        return Err(TbxError::Other(
            "QR 画像の寸法が異常です（幅・高さ・行長を確認できません）".into(),
        ));
    }

    let mut luminance = Vec::with_capacity(width * height);
    for row in buffer.chunks_exact(line_size).take(height) {
        for x in 0..width {
            let px = &row[x * channels..x * channels + channels];
            let (r, g, b, a) = match channels {
                1 => (px[0], px[0], px[0], 255u8),
                2 => (px[0], px[0], px[0], px[1]),
                3 => (px[0], px[1], px[2], 255),
                _ => (px[0], px[1], px[2], px[3]),
            };
            // 透過は白背景に合成する（QR の静穏帯は白なので輝度が保たれる）。
            let alpha = a as u32;
            let compose = |c: u8| ((c as u32 * alpha + 255 * (255 - alpha)) / 255) as u8;
            let (r, g, b) = (compose(r), compose(g), compose(b));
            let l = (299 * r as u32 + 587 * g as u32 + 114 * b as u32) / 1000;
            luminance.push(l as u8);
        }
    }
    if luminance.len() != width * height {
        return Err(TbxError::Other(
            "QR 画像の行数がヘッダと一致しません（切り詰められた PNG を疑ってください）".into(),
        ));
    }
    Ok((width, height, luminance))
}

/// 導出した格子。
struct Grid {
    /// 1 辺のモジュール数（正方形でない画像はエラーにする）。
    modules: usize,
    dark: Vec<bool>,
}

impl fmt::Debug for Grid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 格子そのものは巨大なので、辺の長さと暗点の数だけ出す。
        let dark_count = self.dark.iter().filter(|&&d| d).count();
        f.debug_struct("Grid")
            .field("modules", &self.modules)
            .field("dark_cells", &dark_count)
            .finish()
    }
}

/// 輝度から暗点の外接矩形・モジュール幅・格子を導出する（画像の実寸から測り、定数は焼き込まない）。
fn derive_grid(width: usize, height: usize, luminance: &[u8]) -> Result<Grid, TbxError> {
    if luminance.len() != width * height {
        return Err(TbxError::Other(
            "QR 画像の画素数が寸法と一致しません".into(),
        ));
    }
    let dark = luminance.iter().map(|&l| l < 128).collect::<Vec<bool>>();

    // 暗点の外接矩形。
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for y in 0..height {
        for x in 0..width {
            if dark[y * width + x] {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 == usize::MAX {
        return Err(TbxError::Other(
            "QR 画像に暗い画素がありません（白紙か、白背景への合成に失敗しています）".into(),
        ));
    }

    // 左上の位置検出パターンは 7 モジュール幅なので、暗連続長 / 7 がモジュール幅。
    let mut run = 0usize;
    for x in x0..=x1 {
        if dark[y0 * width + x] {
            run += 1;
        } else {
            break;
        }
    }
    if run == 0 {
        return Err(TbxError::Other(
            "QR 画像の左上に暗連続長を測れませんでした".into(),
        ));
    }
    let pitch = run as f32 / 7.0;
    if !pitch.is_finite() || pitch < 1.0 {
        return Err(TbxError::Other(format!(
            "QR 画像の 1 モジュール幅が {pitch:.2}px と小さすぎます（暗連続長 {run}px）"
        )));
    }

    let bbox_width = x1 - x0 + 1;
    let bbox_height = y1 - y0 + 1;
    let modules = (bbox_width as f32 / pitch).round() as usize;
    if modules == 0 || modules < 7 {
        return Err(TbxError::Other(format!(
            "QR 画像からモジュール数を決められません（外接幅 {bbox_width}px・推定 {modules} モジュール）"
        )));
    }
    // 正方形でない画像は格子として読めない。推測で埋めずに失敗させる。
    let modules_h = (bbox_height as f32 / pitch).round() as usize;
    if modules_h != modules {
        return Err(TbxError::Other(format!(
            "QR 画像が正方形の格子ではありません（横 {modules} / 縦 {modules_h} モジュール）"
        )));
    }

    // 各モジュールの中心をサンプルする。
    let mut cells = vec![false; modules * modules];
    for j in 0..modules {
        for i in 0..modules {
            let sx = x0 + ((i as f32 + 0.5) * pitch).round() as usize;
            let sy = y0 + ((j as f32 + 0.5) * pitch).round() as usize;
            if sx >= width || sy >= height || sx > x1 || sy > y1 {
                return Err(TbxError::Other(format!(
                    "QR 画像のサンプル点 ({sx}, {sy}) が外接矩形の外です（格子の導出に失敗）"
                )));
            }
            cells[j * modules + i] = dark[sy * width + sx];
        }
    }
    Ok(Grid {
        modules,
        dark: cells,
    })
}

/// 格子を `▀`（Unicode 半ブロック）で描く。
///
/// 1 行で縦 2 モジュール。前景=黒・背景=白を ANSI で明示するので暗い配色の端末でも反転しない。
fn render_grid(grid: &Grid) -> String {
    const BLACK_FG: u8 = 30;
    const WHITE_FG: u8 = 37;
    const BLACK_BG: u8 = 40;
    const WHITE_BG: u8 = 47;

    let modules = grid.modules;
    let chars_width = modules + QUIET_MODULES * 2;
    // 半ブロック 1 行は縦 2 モジュール。静穏帯 4 モジュールは上下 2 行ずつ。
    let quiet_rows = QUIET_MODULES / 2;
    let quiet_line = format!(
        "\x1b[{WHITE_BG}m\x1b[{BLACK_FG}m{}\x1b[0m",
        " ".repeat(chars_width)
    );

    let mut lines: Vec<String> = Vec::with_capacity(quiet_rows * 2 + modules.div_ceil(2));
    for _ in 0..quiet_rows {
        lines.push(quiet_line.clone());
    }
    for row in 0..modules.div_ceil(2) {
        let top = row * 2;
        let bottom = top + 1;
        let mut line = format!("\x1b[{WHITE_BG}m\x1b[{BLACK_FG}m");
        line.push_str(&" ".repeat(QUIET_MODULES));
        let mut fg = BLACK_FG;
        let mut bg = WHITE_BG;
        for col in 0..modules {
            let upper = grid.dark[top * modules + col];
            // 最終行で相手がない下半分は「明」として白のまま残す。
            let lower = if bottom < modules {
                grid.dark[bottom * modules + col]
            } else {
                false
            };
            let want_fg = if upper { BLACK_FG } else { WHITE_FG };
            let want_bg = if lower { BLACK_BG } else { WHITE_BG };
            if want_fg != fg || want_bg != bg {
                line.push_str(&format!("\x1b[{want_bg}m\x1b[{want_fg}m"));
                fg = want_fg;
                bg = want_bg;
            }
            line.push('▀');
        }
        // 右の静穏帯も白で塗る（直前のモジュールが暗だと黒背景のままになる）。
        if bg != WHITE_BG {
            line.push_str(&format!("\x1b[{WHITE_BG}m\x1b[{BLACK_FG}m"));
        }
        line.push_str(&" ".repeat(QUIET_MODULES));
        line.push_str("\x1b[0m");
        lines.push(line);
    }
    for _ in 0..quiet_rows {
        lines.push(quiet_line.clone());
    }
    lines.join("\n")
}

