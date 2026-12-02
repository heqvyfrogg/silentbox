//! WebDAV バックエンド。待受は 127.0.0.1 のみ（Basic 認証が平文で流れるため）。

use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use bytes::Bytes;
use futures::stream;
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Full, StreamBody};
use hyper::body::{Body as HttpBody, Frame};
use hyper::header::{
    HeaderValue, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use terabox_core::error::TbxError;
use terabox_core::models::FsEntry;
use terabox_core::session::Session;
use terabox_core::vfs::{normalize_path, RemoteFs};
use tokio::net::TcpListener;

use crate::remote::TeraBoxFs;

type Body = UnsyncBoxBody<Bytes, std::io::Error>;

const STREAM_CHUNK: u64 = 1024 * 1024;

pub async fn serve_and_connect(session: Session, drive: &str, port: u16) -> anyhow::Result<()> {
    let api = terabox_core::api::ApiClient::new(session.clone())?;
    let fs: Arc<dyn RemoteFs + Send + Sync> = Arc::new(TeraBoxFs::new(api, session));
    serve_fs_and_connect(fs, drive, port).await
}

pub async fn serve_fs_and_connect(
    fs: Arc<dyn RemoteFs + Send + Sync>,
    drive: &str,
    port: u16,
) -> anyhow::Result<()> {

    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let listener = TcpListener::bind(addr).await.map_err(|e| {
        anyhow::anyhow!(
            "ポート {port} を待ち受けできませんでした（既に使用中の可能性があります）: {e}"
        )
    })?;
    let actual_port = listener.local_addr()?.port();

    println!("WebDAV サーバを http://127.0.0.1:{actual_port}/ で起動しました。");
    println!("ドライブ {drive} を割り当てます...");

// 受付ループを先に回す（`net use` は OPTIONS / PROPFIND の応答を待つため、後だとシステムエラー 67）。
    let server = tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(v) => v,
                Err(_) => break,
            };
            let fs = Arc::clone(&fs);
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(
                        io,
                        hyper::service::service_fn(move |req| {
                            let fs = Arc::clone(&fs);
                            async move { handle(fs, req).await }
                        }),
                    )
                    .await;
            });
        }
    });

    let drive_owned = drive.to_string();
    let connected = tokio::task::spawn_blocking(move || connect_drive(&drive_owned, actual_port))
        .await
        .unwrap_or_else(|e| Err(anyhow::anyhow!("割り当てタスクが落ちました: {e}")));
    if let Err(e) = connected {
        server.abort();
        return Err(e);
    }
    println!("{drive} を割り当てました。Ctrl+C で終了します（終了時に切断します）。");

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = server => {}
    }

    disconnect_drive(drive);
    println!("{drive} を切断しました。");
    Ok(())
}

fn connect_drive(drive: &str, port: u16) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        let letter = drive.trim_end_matches(':');
        if letter.len() != 1 || !letter.chars().next().unwrap().is_ascii_alphabetic() {
            anyhow::bail!("ドライブレターの指定が不正です（例: T:）: {drive}");
        }

        let _ = std::process::Command::new("net")
            .args(["use", &format!("{letter}:"), "/delete", "/y"])
            .output();

        let output = std::process::Command::new("net")
            .args([
                "use",
                &format!("{letter}:"),
                &format!("http://127.0.0.1:{port}/"),
            ])
            .output()?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            anyhow::bail!(
                "ドライブの割り当てに失敗しました（net use {letter}:）: {}{}",
                stdout.trim(),
                stderr.trim()
            );
        }
        let _ = drive;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = drive;
        let url = format!("http://127.0.0.1:{port}/");
        println!("WebDAV の URL: {url}");
        println!("この環境では自動でマウントしません。次のいずれかで繋いでください:");
        println!("  gvfs-mount dav://127.0.0.1:{port}/        （GNOME）");
        println!("  mount -t davfs {url} <マウント先>          （davfs2・要 root）");
        println!("または `tbx mount <ディレクトリ> --mode fuse`（FUSE ビルド時）を使います。");
        Ok(())
    }
}

fn disconnect_drive(drive: &str) {
    #[cfg(windows)]
    {
        let letter = drive.trim_end_matches(':');
        let _ = std::process::Command::new("net")
            .args(["use", &format!("{letter}:"), "/delete", "/y"])
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = drive;
    }
}

pub async fn handle<B>(fs: Arc<dyn RemoteFs + Send + Sync>, req: Request<B>) -> Result<Response<Body>, Infallible>
where
    B: HttpBody<Data = Bytes> + Send + 'static,
    B::Error: std::fmt::Display,
{
    let method = req.method().clone();
    let path = percent_decode(req.uri().path());
    let depth = req
        .headers()
        .get("Depth")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let destination = req
        .headers()
        .get("Destination")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let response = match method.as_str() {
        "OPTIONS" => options_response(),
        "PROPFIND" => propfind(fs.as_ref(), &path, &req).await,
        "GET" => get_file(&fs, &path, &req, false).await,
        "HEAD" => get_file(&fs, &path, &req, true).await,
        "PUT" => put_file(fs.as_ref(), &path, req).await,
        "DELETE" => delete_path(fs.as_ref(), &path).await,
        "MKCOL" => mkcol(fs.as_ref(), &path).await,
        "MOVE" => move_path(fs.as_ref(), &path, &req).await,
        "PROPPATCH" => proppatch(&path, req).await,
        "LOCK" => lock_response(&path),
        "UNLOCK" => {
            let mut resp = Response::new(empty_body());
            *resp.status_mut() = StatusCode::NO_CONTENT;
            resp
        }
        _ => text_response(StatusCode::METHOD_NOT_ALLOWED, "未対応のメソッドです"),
    };

    tracing::debug!(
        method = %method,
        path = %path,
        depth = %depth,
        destination = %destination,
        status = response.status().as_u16(),
        "webdav"
    );

    Ok(response)
}

fn percent_decode(input: &str) -> String {
    terabox_core::percent::decode(input)
}

fn boxed(body: Full<Bytes>) -> Body {
    BodyExt::boxed_unsync(body.map_err(|never| match never {}))
}

fn empty_body() -> Body {
    boxed(Full::new(Bytes::new()))
}

fn options_response() -> Response<Body> {
    let mut resp = Response::new(empty_body());
    *resp.status_mut() = StatusCode::OK;
    let headers = resp.headers_mut();
    headers.insert("DAV", HeaderValue::from_static("1, 2"));
    headers.insert(
        "Allow",
        HeaderValue::from_static(
            "OPTIONS, GET, HEAD, PUT, DELETE, PROPFIND, PROPPATCH, MKCOL, MOVE, LOCK, UNLOCK",
        ),
    );
    headers.insert("MS-Author-Via", HeaderValue::from_static("DAV"));
    resp
}

const ERRNO_NOT_FOUND: i64 = -9;

// errno -9（一覧未反映）は 404 にする（502 だと Windows が操作を中断する）。
fn not_found_or_gateway(e: &terabox_core::TbxError) -> Response<Body> {
    if let terabox_core::TbxError::Api(api) = e {
        if api.errno == ERRNO_NOT_FOUND {
            return text_response(StatusCode::NOT_FOUND, "見つかりません");
        }
    }
    text_response(StatusCode::BAD_GATEWAY, &format!("{e}"))
}

fn text_response(status: StatusCode, message: &str) -> Response<Body> {
    let mut resp = Response::new(boxed(Full::new(Bytes::from(message.to_string()))));
    *resp.status_mut() = status;
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp
}

async fn propfind<B>(
    fs: &(dyn RemoteFs + Send + Sync),
    path: &str,
    req: &Request<B>,
) -> Response<Body>
where
    B: HttpBody<Data = Bytes>,
{
    let depth = req
        .headers()
        .get("Depth")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("1");

    if depth == "infinity" {
        return text_response(
            StatusCode::FORBIDDEN,
            "Depth: infinity は未対応です。Depth: 0 か 1 を指定してください。",
        );
    }

    let p = normalize_path(path);

    let mut items: Vec<(String, Option<FsEntry>)> = Vec::new();
    match fs.metadata(&p).await {
        Ok(Some(meta)) => {
// 自身も実体の種別で返す（コレクション扱いだと同名フォルダがあると誤解されコピーが失敗する）。
            items.push((
                p.clone(),
                Some(FsEntry {
                    fs_id: String::new(),
                    server_filename: if p == "/" {
                        String::new()
                    } else {
                        p.rsplit('/').next().unwrap_or(&p).to_string()
                    },
                    path: p.clone(),
                    isdir: meta.is_dir,
                    size: meta.size,
                    server_mtime: meta.mtime,
                    server_ctime: meta.mtime,
                    md5: String::new(),
                    thumbs: None,
                    category: None,
                }),
            ));
        }
        Ok(None) => return text_response(StatusCode::NOT_FOUND, "見つかりません"),
        Err(e) => return not_found_or_gateway(&e),
    }

    if depth == "1" {
        if let Ok(list) = fs.read_dir(&p).await {
            for entry in list {
                items.push((entry.path.clone(), Some(entry)));
            }
        }
    }

    let xml = build_multistatus(&items);
    let mut resp = Response::new(boxed(Full::new(Bytes::from(xml))));
    *resp.status_mut() = StatusCode::MULTI_STATUS;
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/xml; charset=utf-8"),
    );
    resp
}

fn build_multistatus(items: &[(String, Option<FsEntry>)]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#,
    );
    for (path, entry) in items {
        let is_dir = entry.as_ref().map(|e| e.isdir).unwrap_or(true);
        let size = entry.as_ref().map(|e| e.size).unwrap_or(0);
        let mtime = entry.as_ref().map(|e| e.server_mtime).unwrap_or(0);
        let href = encode_href(path, is_dir);
        let display = if path == "/" {
            "/".to_string()
        } else {
            path.rsplit('/').next().unwrap_or(path).to_string()
        };
        xml.push_str("<D:response><D:href>");
        xml.push_str(&href);
        xml.push_str("</D:href><D:propstat><D:prop>");
        xml.push_str("<D:displayname>");
        xml.push_str(&xml_escape(&display));
        xml.push_str("</D:displayname>");
        if is_dir {
            xml.push_str("<D:resourcetype><D:collection/></D:resourcetype>");
            xml.push_str("<D:getcontentlength>0</D:getcontentlength>");
            xml.push_str("<D:getcontenttype>httpd/unix-directory</D:getcontenttype>");
        } else {
            xml.push_str("<D:resourcetype/>");
            xml.push_str(&format!("<D:getcontentlength>{size}</D:getcontentlength>"));
            xml.push_str("<D:getcontenttype>application/octet-stream</D:getcontenttype>");
        }
        if mtime > 0 {
            if let Some(dt) = chrono::DateTime::from_timestamp(mtime, 0) {
                xml.push_str(&format!(
                    "<D:getlastmodified>{}</D:getlastmodified>",
                    dt.format("%a, %d %b %Y %H:%M:%S GMT")
                ));
            }
        }
        xml.push_str("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
    }
    xml.push_str("</D:multistatus>");
    xml
}

fn encode_href(path: &str, is_dir: bool) -> String {
    let encoded: String = path
        .split('/')
        .map(|seg| urlencoding::encode(seg).into_owned())
        .collect::<Vec<_>>()
        .join("/");
    if is_dir && !encoded.ends_with('/') {
        format!("{encoded}/")
    } else if encoded.is_empty() {
        "/".to_string()
    } else {
        encoded
    }
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[derive(Debug, PartialEq, Eq)]
enum RangeRequest {
    Full,
    Unsatisfiable(u64),
    Partial(u64, u64),
}

fn parse_range(header: Option<&str>, total: u64) -> RangeRequest {
    let Some(header) = header else {
        return RangeRequest::Full;
    };
    let Some(spec) = header.trim().strip_prefix("bytes=") else {
        return RangeRequest::Full;
    };
    if spec.contains(',') {
        return RangeRequest::Full;
    }
    let Some((a, b)) = spec.split_once('-') else {
        return RangeRequest::Full;
    };

    let a = a.trim();
    let b = b.trim();

    if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else {
            return RangeRequest::Full;
        };
        if n == 0 || total == 0 {
            return RangeRequest::Unsatisfiable(total);
        }
        let n = n.min(total);
        return RangeRequest::Partial(total - n, total - 1);
    }

    let Ok(start) = a.parse::<u64>() else {
        return RangeRequest::Full;
    };
    if start >= total {
        return RangeRequest::Unsatisfiable(total);
    }
    let end = if b.is_empty() {
        total - 1
    } else {
        match b.parse::<u64>() {
            Ok(v) => v.min(total - 1),
            Err(_) => return RangeRequest::Full,
        }
    };
    if end < start {
        return RangeRequest::Unsatisfiable(total);
    }
    RangeRequest::Partial(start, end)
}

async fn get_file<B>(
    fs: &Arc<dyn RemoteFs + Send + Sync>,
    path: &str,
    req: &Request<B>,
    head_only: bool,
) -> Response<Body>
where
    B: HttpBody<Data = Bytes>,
{
    let p = normalize_path(path);
    let meta = match fs.metadata(&p).await {
        Ok(Some(m)) => m,
        Ok(None) => return text_response(StatusCode::NOT_FOUND, "見つかりません"),
        Err(e) => return text_response(StatusCode::BAD_GATEWAY, &format!("{e}")),
    };
    if meta.is_dir {
        return text_response(StatusCode::METHOD_NOT_ALLOWED, "フォルダは取得できません");
    }

    let range_header = req
        .headers()
        .get(hyper::header::RANGE)
        .and_then(|v| v.to_str().ok());

    let (status, start, end) = match parse_range(range_header, meta.size) {
        RangeRequest::Unsatisfiable(total) => {
            let mut resp = text_response(
                StatusCode::RANGE_NOT_SATISFIABLE,
                "要求された範囲がファイルサイズを超えています",
            );
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{total}")) {
                resp.headers_mut().insert(CONTENT_RANGE, v);
            }
            return resp;
        }
        RangeRequest::Full => (StatusCode::OK, 0, meta.size.saturating_sub(1)),
        RangeRequest::Partial(s, e) => (StatusCode::PARTIAL_CONTENT, s, e),
    };

    let length = if meta.size == 0 {
        0
    } else {
        end.saturating_sub(start) + 1
    };

    let body: Body = if head_only || length == 0 {
        empty_body()
    } else {
        stream_file(Arc::clone(fs), &p, start, length)
    };

    let mut resp = Response::new(body);
    *resp.status_mut() = status;
    let headers = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&length.to_string()) {
        headers.insert(CONTENT_LENGTH, v);
    }
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(
        hyper::header::ACCEPT_RANGES,
        HeaderValue::from_static("bytes"),
    );
    if status == StatusCode::PARTIAL_CONTENT {
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{end}/{}", meta.size)) {
            headers.insert(CONTENT_RANGE, v);
        }
    }
    resp
}

fn stream_file(fs: Arc<dyn RemoteFs + Send + Sync>, path: &str, start: u64, length: u64) -> Body {
    let path = path.to_string();

    let state = (start, length, path);
    let chunks = stream::unfold(state, move |(offset, remaining, path)| {
        let fs = Arc::clone(&fs);
        async move {
            if remaining == 0 {
                return None;
            }
            let want = remaining.min(STREAM_CHUNK);
            match fs.read_range(&path, offset, want).await {
                Ok(data) if !data.is_empty() => {
                    let n = data.len() as u64;
                    Some((
                        Ok::<_, std::io::Error>(Frame::data(Bytes::from(data))),
                        (offset + n, remaining.saturating_sub(n), path),
                    ))
                }
                Ok(_) => Some((
                    Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "読み出しが途中で終わりました",
                    )),
                    (offset, 0, path),
                )),
                Err(e) => Some((
                    Err(std::io::Error::new(std::io::ErrorKind::Other, e.to_string())),
                    (offset, 0, path),
                )),
            }
        }
    });

    BodyExt::boxed_unsync(StreamBody::new(chunks))
}

async fn put_file<B>(
    fs: &(dyn RemoteFs + Send + Sync),
    path: &str,
    req: Request<B>,
) -> Response<Body>
where
    B: HttpBody<Data = Bytes> + Send + 'static,
    B::Error: std::fmt::Display,
{
    let p = normalize_path(path);
    let body = match req.into_body().collect().await {
        Ok(b) => b.to_bytes(),
        Err(e) => {
            return text_response(StatusCode::BAD_REQUEST, &format!("本文を読めません: {e}"))
        }
    };
    match fs.write(&p, &body).await {
        Ok(()) => {
            let mut resp = Response::new(empty_body());
            *resp.status_mut() = StatusCode::CREATED;
            resp
        }
        Err(e) => text_response(StatusCode::BAD_GATEWAY, &format!("{e}")),
    }
}

async fn delete_path(fs: &(dyn RemoteFs + Send + Sync), path: &str) -> Response<Body> {
    let p = normalize_path(path);
    match fs.delete(&p).await {
        Ok(()) => {
            let mut resp = Response::new(empty_body());
            *resp.status_mut() = StatusCode::NO_CONTENT;
            resp
        }
        Err(e) => text_response(StatusCode::BAD_GATEWAY, &format!("{e}")),
    }
}

async fn mkcol(fs: &(dyn RemoteFs + Send + Sync), path: &str) -> Response<Body> {
    let p = normalize_path(path);
    match fs.create_dir(&p).await {
        Ok(()) => {
            let mut resp = Response::new(empty_body());
            *resp.status_mut() = StatusCode::CREATED;
            resp
        }
        Err(e) => text_response(StatusCode::BAD_GATEWAY, &format!("{e}")),
    }
}

/// `PROPPATCH` に 207 で応答する（405 だと Windows はコピーを失敗させる）。
async fn proppatch<B>(path: &str, req: Request<B>) -> Response<Body>
where
    B: HttpBody<Data = Bytes>,
    B::Error: std::fmt::Display,
{
    let body = match req.into_body().collect().await {
        Ok(b) => String::from_utf8_lossy(&b.to_bytes()).into_owned(),
        Err(_) => String::new(),
    };

    let mut names: Vec<String> = Vec::new();
    let mut rest = body.as_str();
    while let Some(i) = rest.find("<D:") {
        rest = &rest[i + 3..];
        let Some(j) = rest.find('>') else { break };
        let name = &rest[..j];
        if !name.starts_with("Win32")
            && !name.starts_with("GetLastModified")
            && !name.starts_with("getlastmodified")
        {
            continue;
        }
        if !names.iter().any(|n| n == name) && name.chars().all(|c| c.is_ascii_alphanumeric()) {
            names.push(name.to_string());
        }
    }

    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:" xmlns:Z="urn:schemas-microsoft-com:">"#,
    );
    xml.push_str("<D:response><D:href>");
    xml.push_str(&encode_href(&normalize_path(path), false));
    xml.push_str("</D:href>");
    if names.is_empty() {
        xml.push_str("<D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat>");
    } else {
        xml.push_str("<D:propstat><D:prop>");
        for name in &names {
            if name.starts_with("Win32") {
                xml.push_str(&format!("<Z:{name}/>"));
            } else {
                xml.push_str(&format!("<D:{name}/>"));
            }
        }
        xml.push_str("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>");
    }
    xml.push_str("</D:response></D:multistatus>");

    let mut resp = Response::new(boxed(Full::new(Bytes::from(xml))));
    *resp.status_mut() = StatusCode::MULTI_STATUS;
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/xml; charset=utf-8"),
    );
    resp
}

/// `LOCK` に 200 と `Lock-Token` を返す（405 だと Windows はコピーを止める）。
fn lock_response(path: &str) -> Response<Body> {
    let token = "opaquelocktoken:silentbox-00000000-0000-0000-0000-000000000000";
    let xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><D:prop xmlns:D="DAV:"><D:lockdiscovery><D:activelock><D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope><D:depth>infinity</D:depth><D:locktoken><D:href>{token}</D:href></D:locktoken><D:lockroot><D:href>{}</D:href></D:lockroot></D:activelock></D:lockdiscovery></D:prop>"#,
        encode_href(&normalize_path(path), true)
    );
    let mut resp = Response::new(boxed(Full::new(Bytes::from(xml))));
    *resp.status_mut() = StatusCode::OK;
    let headers = resp.headers_mut();
    headers.insert("Lock-Token", HeaderValue::from_static(token));
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/xml; charset=utf-8"),
    );
    resp
}

async fn move_path<B>(
    fs: &(dyn RemoteFs + Send + Sync),
    path: &str,
    req: &Request<B>,
) -> Response<Body>
where
    B: HttpBody<Data = Bytes>,
{
    let dest_header = match req.headers().get("Destination").and_then(|v| v.to_str().ok()) {
        Some(v) => v.to_string(),
        None => return text_response(StatusCode::BAD_REQUEST, "Destination がありません"),
    };
    let dest_path = match dest_header.find("://") {
        Some(i) => match dest_header[i + 3..].find('/') {
            Some(j) => percent_decode(&dest_header[i + 3 + j..]),
            None => return text_response(StatusCode::BAD_REQUEST, "Destination の形式が不正です"),
        },
        None => percent_decode(&dest_header),
    };
    match fs.rename(path, &dest_path).await {
        Ok(()) => {
            let mut resp = Response::new(empty_body());
            *resp.status_mut() = StatusCode::CREATED;
            resp
        }
        Err(e) => text_response(StatusCode::BAD_GATEWAY, &format!("{e}")),
    }
}

#[allow(dead_code)]
fn describe(err: &TbxError) -> String {
    err.to_string()
}

