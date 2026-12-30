use super::*;
use axum::{
    Router,
    body::Bytes,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use std::{
    net::SocketAddr,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::{sync::Semaphore, time::timeout};

type Files = BTreeMap<String, Bytes>;
static EMBEDDED: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/assets.rs"));
struct Server {
    host: String,
    secret: String,
    files: Files,
    slots: Arc<Semaphore>,
    next: AtomicU64,
    tx: mpsc::Sender<Request>,
}
fn load(root: &Path, dir: &Path, files: &mut Files) -> std::io::Result<()> {
    for entry in dir.read_dir()? {
        let e = entry?;
        let path = e.path();
        if e.file_type()?.is_dir() {
            load(root, &path, files)?
        } else if e.file_type()?.is_file() {
            let key = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            files.insert(key, Bytes::from(std::fs::read(path)?));
        }
    }
    Ok(())
}
pub(super) fn start(
    addr: SocketAddr,
    root: Option<&Path>,
    tx: mpsc::Sender<Request>,
    stop: oneshot::Receiver<()>,
) -> Result<String, String> {
    let mut files = Files::new();
    if let Some(root) = root {
        load(root, root, &mut files).map_err(|e| format!("--web-root: {e}"))?
    } else {
        for &(name, data) in EMBEDDED {
            files.insert(name.into(), Bytes::from_static(data));
        }
    }
    #[cfg(feature = "license-notice")]
    files.insert(
        "THIRD-PARTY-LICENSES.txt".into(),
        Bytes::from_static(crate::cli::LICENSE_NOTICE.as_bytes()),
    );
    if !files.contains_key("index.html") {
        return Err(
            "this build of mimop has no web client. Build it (docs/browser.md, \"Build the client\") or pass --web-root".into(),
        );
    }
    let mut random = [0; 48];
    getrandom::fill(&mut random).map_err(|e| format!("web token: {e}"))?;
    let hex = |bytes: &[u8]| bytes.iter().map(|n| format!("{n:02x}")).collect::<String>();
    let secret = hex(&random[..32]);
    let listener = std::net::TcpListener::bind(addr).map_err(|e| format!("--web bind: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let host = if addr.port() == 80 {
        match addr.ip() {
            std::net::IpAddr::V4(ip) => ip.to_string(),
            std::net::IpAddr::V6(ip) => format!("[{ip}]"),
        }
    } else {
        addr.to_string()
    };
    let app = Router::new()
        .route("/ws", get(upgrade))
        .fallback(get(asset))
        .with_state(Arc::new(Server {
            host: host.clone(),
            secret: secret.clone(),
            files,
            slots: Arc::new(Semaphore::new(8)),
            next: AtomicU64::new(1),
            tx,
        }));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let listener = {
        let _guard = rt.enter();
        tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?
    };
    std::thread::Builder::new()
        .name("mimop-web".into())
        .spawn(move || {
            rt.block_on(async move {
                tokio::select! {
                    _ = stop => {},
                    result = axum::serve(Limited(listener,Arc::new(Semaphore::new(32))),app) => {
                        if let Err(e)=result { eprintln!("web: {e}") }
                    }
                }
            })
        })
        .map_err(|e| e.to_string())?;
    if !addr.ip().is_loopback() {
        eprintln!(
            "Warning: --web connection is not encrypted. Anyone with the URL can control this run."
        )
    }
    eprintln!("Open http://{host}/#token={secret}");
    Ok(hex(&random[32..]))
}
pub(super) fn allowed(expected: &str, host: &str, origin: Option<&str>) -> bool {
    expected == host && origin == Some(format!("http://{host}").as_str())
}
// RFC 6455 §4.2.2: validate the browser origin before switching protocols.
fn header<'a>(h: &'a HeaderMap, key: &str) -> &'a str {
    h.get(key).and_then(|v| v.to_str().ok()).unwrap_or("")
}
async fn asset(State(s): State<Arc<Server>>, h: HeaderMap, u: Uri) -> Response {
    if header(&h, "host") != s.host || has_body(&h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let key = match u.path() {
        "/" => "index.html",
        p => &p[1..],
    };
    let Some(data) = s.files.get(key) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match key.rsplit('.').next().unwrap() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript",
        "css" => "text/css",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    (
        [
            ("content-type", mime),
            ("referrer-policy", "no-referrer"),
            ("x-frame-options", "DENY"),
            ("cache-control", "no-store"),
        ],
        data.clone(),
    )
        .into_response()
}
async fn upgrade(State(s): State<Arc<Server>>, h: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if has_body(&h) || !allowed(&s.host, header(&h, "host"), Some(header(&h, "origin"))) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(slot) = s.slots.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    ws.max_frame_size(LIMIT)
        .max_message_size(LIMIT)
        .on_upgrade(move |mut socket| async move {
            let _slot = slot;
            let Ok(Some(Ok(Message::Text(t)))) =
                timeout(Duration::from_secs(5), socket.recv()).await
            else {
                return;
            };
            if !auth(&s.secret, &t) {
                let _ = socket.send(denied()).await;
                return;
            }
            let _ = serve(s, &mut socket).await;
        })
}
async fn serve(s: Arc<Server>, ws: &mut WebSocket) -> Option<()> {
    let id = s.next.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    s.tx.send(Request::Join(id, tx)).await.ok()?;
    let mut updates = rx.await.ok()?;
    loop {
        let packet = tokio::select! {
            p = updates.recv() => p?,
            msg = ws.recv() => {
                let text = match msg?.ok()? {
                    Message::Text(t) => t,
                    Message::Binary(bytes) => {
                        s.tx.send(Request::Chunk(id,bytes)).await.ok()?;
                        continue;
                    }
                    Message::Ping(_) | Message::Pong(_) => continue,
                    _ => return None,
                };
                let v = parse(&text).ok()?;
                let (tx, rx) = oneshot::channel();
                let receipt = matches!(v["type"].as_str(),Some("end"|"save_state"|"reset"|"set_components"|"set_mmio_policy"|"clear_boot_rom"))
                    .then(||Message::text(json!({"type":"received","id":v["id"]}).to_string()));
                s.tx.send(Request::Command(id, v, tx)).await.ok()?;
                if let Some(msg)=receipt {
                    timeout(Duration::from_secs(5), ws.send(msg)).await.ok()?.ok()?;
                }
                rx.await.ok()?
            }
        };
        for msg in packet {
            timeout(Duration::from_secs(5), ws.send(msg))
                .await
                .ok()?
                .ok()?;
        }
    }
}

fn has_body(h: &HeaderMap) -> bool {
    h.contains_key("transfer-encoding") || !matches!(header(h, "content-length"), "" | "0")
}

// Bound accepted TCP connections too, including incomplete HTTP handshakes.
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
struct Limited(tokio::net::TcpListener, Arc<Semaphore>);
struct Connection {
    stream: tokio::net::TcpStream,
    _permit: tokio::sync::OwnedSemaphorePermit,
}
impl axum::serve::Listener for Limited {
    type Io = Connection;
    type Addr = SocketAddr;
    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
    }
    async fn accept(&mut self) -> (Connection, SocketAddr) {
        let permit = self.1.clone().acquire_owned().await.unwrap();
        let (stream, addr) = axum::serve::Listener::accept(&mut self.0).await;
        (
            Connection {
                stream,
                _permit: permit,
            },
            addr,
        )
    }
}
impl AsyncRead for Connection {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}
impl AsyncWrite for Connection {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
