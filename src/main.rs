mod sessions;

use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Multipart, Path, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post},
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use qrcode::{QrCode, render::svg};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    path::{Path as FsPath, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{fs, io::AsyncWriteExt, net::UdpSocket, sync::RwLock};
use tokio_util::io::ReaderStream;
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

const PORT: u16 = 8767;
const DISCOVERY_PORT: u16 = 8768;
const MAX_FILE_SIZE: u64 = 2 * 1024 * 1024 * 1024;
const SHARE_LIFETIME: Duration = Duration::from_secs(900);
type Error = (StatusCode, &'static str);
const DENIED: Error = (StatusCode::UNAUTHORIZED, "Open a valid ThinkShare link.");
const IO_ERROR: Error = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "Cannot access the receive folder.",
);
const MISSING: Error = (StatusCode::NOT_FOUND, "File not found.");
const BAD_NAME: Error = (StatusCode::BAD_REQUEST, "Invalid filename.");
const INTERRUPTED: Error = (StatusCode::BAD_REQUEST, "Upload interrupted.");
const TOO_LARGE: Error = (StatusCode::PAYLOAD_TOO_LARGE, "File exceeds 2 GiB.");

struct AppState {
    sessions: sessions::Sessions,
    owner: String,
    guest: String,
    device: Device,
    receive_dir: PathBuf,
    peers: RwLock<HashMap<String, (Device, Instant)>>,
    shares: RwLock<HashMap<String, (String, Instant, bool)>>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Device {
    id: String,
    name: String,
    url: String,
}

#[derive(Serialize, Deserialize)]
struct Beacon {
    app: String,
    #[serde(flatten)]
    device: Device,
}

#[derive(Serialize, Clone)]
struct FileInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    delivery: Option<String>,
    name: String,
    size: u64,
    modified: u64,
}

fn key() -> String {
    Uuid::new_v4().simple().to_string()
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|name| name.trim().to_string())
        .unwrap_or_else(|_| "ThinkShare".into())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn unique_name(name: &str, counter: u32) -> String {
    if counter == 0 {
        return name.to_owned();
    }
    let path = FsPath::new(name);
    let stem = path.file_stem().unwrap().to_string_lossy();
    let ext = path
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    let suffix = format!(" ({counter})");
    let limit = 255usize.saturating_sub(suffix.len() + ext.len());
    let mut end = limit.min(stem.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}{ext}", &stem[..end])
}

impl AppState {
    fn is_owner(&self, addr: SocketAddr, headers: &HeaderMap) -> bool {
        addr.ip().is_loopback()
            && headers
                .get("x-thinkshare-key")
                .is_some_and(|v| v == &self.owner)
    }

    fn authorized(&self, addr: SocketAddr, headers: &HeaderMap) -> bool {
        self.is_owner(addr, headers)
            || headers
                .get("x-thinkshare-key")
                .is_some_and(|v| v == &self.guest)
    }

    fn pairing_url(&self) -> String {
        format!("{}/#{}", self.device.url, self.guest)
    }
}

async fn status(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    if !state.authorized(addr, &headers) {
        return Err(DENIED);
    }
    let owner = state.is_owner(addr, &headers);
    Ok(Json(serde_json::json!({
        "device": state.device, "owner": owner, "max_file_size": MAX_FILE_SIZE,
        "pairing_url": owner.then(|| state.pairing_url()),
        "receive_dir": owner.then(|| state.receive_dir.display().to_string())
    })))
}

async fn devices(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    if !state.is_owner(addr, &headers) {
        return Err(DENIED);
    }
    let mut peers = state.peers.write().await;
    peers.retain(|_, (_, seen)| seen.elapsed() < Duration::from_secs(12));
    let mut list: Vec<_> = peers.values().map(|(peer, _)| peer.clone()).collect();
    list.sort_by_key(|peer| peer.name.to_lowercase());
    Ok(Json(list))
}

async fn files(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    if !state.is_owner(addr, &headers) {
        let id = state.sessions.identify(&state, addr, &headers).await?;
        return Ok(Json(state.sessions.inbox(&id).await?));
    }
    let mut entries = fs::read_dir(&state.receive_dir)
        .await
        .map_err(|_| IO_ERROR)?;
    let mut items = Vec::new();
    while let Some(entry) = entries.next_entry().await.map_err(|_| IO_ERROR)? {
        let Some(name) = entry
            .file_name()
            .into_string()
            .ok()
            .filter(|n| valid_name(n))
        else {
            continue;
        };
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if meta.is_file() {
            let modified = meta
                .modified()
                .unwrap_or(SystemTime::UNIX_EPOCH)
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            items.push(FileInfo {
                delivery: None,
                name,
                size: meta.len(),
                modified,
            });
        }
    }
    items.sort_by_key(|file| std::cmp::Reverse(file.modified));
    Ok(Json(items))
}

// A dropped request, failed write or cancelled upload must never leave a visible partial file.
struct PartialFile(PathBuf);
impl Drop for PartialFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn upload(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    mut form: Multipart,
) -> Result<impl IntoResponse, Error> {
    // A pasted upload link can only send to the host. Browser sessions require pairing.
    let target = if headers
        .get("x-thinkshare-key")
        .is_some_and(|v| v == &state.guest)
    {
        if headers.contains_key("x-thinkshare-to") {
            return Err(DENIED);
        }
        None
    } else {
        let sender = state.sessions.identify(&state, addr, &headers).await?;
        let target = headers
            .get("x-thinkshare-to")
            .and_then(|v| v.to_str().ok())
            .unwrap_or(&state.device.id);
        if target != sender {
            state.sessions.check_target(&sender, target).await?;
        }
        if target == state.device.id {
            None
        } else {
            Some(target.to_owned())
        }
    };
    let mut saved = Vec::new();
    while let Some(mut field) = form.next_field().await.map_err(|_| INTERRUPTED)? {
        let name = field
            .file_name()
            .filter(|n| valid_name(n))
            .ok_or(BAD_NAME)?
            .to_owned();
        let path = state.receive_dir.join(format!(".{}.part", key()));
        let mut file = fs::File::create_new(&path).await.map_err(|_| IO_ERROR)?;
        let partial = PartialFile(path);
        let mut size = 0;
        while let Some(chunk) = field.chunk().await.map_err(|_| INTERRUPTED)? {
            size += chunk.len() as u64;
            if size > MAX_FILE_SIZE {
                return Err(TOO_LARGE);
            }
            file.write_all(&chunk).await.map_err(|_| IO_ERROR)?;
        }
        file.flush().await.map_err(|_| IO_ERROR)?;
        drop(file);
        if let Some(target) = &target {
            state
                .sessions
                .deliver(target, &partial.0, &name, size)
                .await?;
            saved.push(serde_json::json!({"name": name, "size": size}));
            continue;
        }
        // A hard link publishes the complete file without overwriting a concurrent upload.
        let mut number = 0;
        loop {
            let candidate = unique_name(&name, number);
            match fs::hard_link(&partial.0, state.receive_dir.join(&candidate)).await {
                Ok(()) => {
                    saved.push(serde_json::json!({"name": candidate, "size": size}));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
                Err(_) => return Err(IO_ERROR),
            }
        }
    }
    if saved.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "Select a file."));
    }
    Ok(Json(saved))
}

async fn file_path(state: &AppState, name: &str) -> Result<PathBuf, Error> {
    if !valid_name(name) {
        return Err(BAD_NAME);
    }
    let path = state.receive_dir.join(name);
    if !fs::symlink_metadata(&path)
        .await
        .map_err(|_| MISSING)?
        .is_file()
    {
        return Err(MISSING);
    }
    Ok(path)
}

async fn send_file(state: &AppState, name: &str) -> Result<Response, Error> {
    send_path(file_path(state, name).await?, name).await
}

async fn send_path(path: PathBuf, name: &str) -> Result<Response, Error> {
    let file = fs::File::open(path).await.map_err(|_| MISSING)?;
    let size = file.metadata().await.map_err(|_| IO_ERROR)?.len();
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        utf8_percent_encode(name, NON_ALPHANUMERIC)
    );
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        Body::from_stream(ReaderStream::new(file)),
    )
        .into_response())
}

async fn delete_file(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<StatusCode, Error> {
    if !state.is_owner(addr, &headers) {
        return Err(DENIED);
    }
    fs::remove_file(file_path(&state, &name).await?)
        .await
        .map_err(|_| IO_ERROR)?;
    state
        .shares
        .write()
        .await
        .retain(|_, (file, _, _)| file != &name);
    Ok(StatusCode::NO_CONTENT)
}

async fn share(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<impl IntoResponse, Error> {
    if !state.is_owner(addr, &headers) {
        return Err(DENIED);
    }
    file_path(&state, &name).await?;
    let id = key();
    let mut shares = state.shares.write().await;
    let local = headers
        .get("x-thinkshare-local")
        .is_some_and(|value| value == "1");
    shares.retain(|_, (_, created, _)| created.elapsed() < SHARE_LIFETIME);
    shares.insert(id.clone(), (name, Instant::now(), local));
    Ok(Json(
        serde_json::json!({"url": format!("{}/s/{id}", if local { format!("http://127.0.0.1:{PORT}") } else { state.device.url.clone() })}),
    ))
}

async fn shared_file(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
) -> Result<Response, Error> {
    let name = state
        .shares
        .read()
        .await
        .get(&id)
        .filter(|(_, created, local)| {
            created.elapsed() < SHARE_LIFETIME && (!local || addr.ip().is_loopback())
        })
        .map(|(name, _, _)| name.clone())
        .ok_or((StatusCode::GONE, "This link has expired."))?;
    send_file(&state, &name).await
}

async fn qr(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    if !state.is_owner(addr, &headers) {
        return Err(DENIED);
    }
    let code = QrCode::new(state.pairing_url()).map_err(|_| IO_ERROR)?;
    Ok((
        [(header::CONTENT_TYPE, "image/svg+xml")],
        code.render::<svg::Color>().min_dimensions(280, 280).build(),
    ))
}

async fn discover(state: Arc<AppState>) -> std::io::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT)).await?;
    socket.set_broadcast(true)?;
    let beacon = serde_json::to_vec(&Beacon {
        app: "thinkshare".into(),
        device: state.device.clone(),
    })?;
    let mut clock = tokio::time::interval(Duration::from_secs(3));
    let mut buffer = [0; 2048];
    loop {
        tokio::select! {
            _ = clock.tick() => {
                let _ = socket.send_to(&beacon, (Ipv4Addr::BROADCAST, DISCOVERY_PORT)).await;
            }
            packet = socket.recv_from(&mut buffer) => {
                let (len, sender) = packet?;
                let Ok(peer) = serde_json::from_slice::<Beacon>(&buffer[..len]) else {continue;};
                let mut device = peer.device;
                if peer.app != "thinkshare" || device.id == state.device.id || device.name.len() > 120
                    || Uuid::parse_str(&device.id).is_err() || !sender.is_ipv4() {continue;}
                // Use the packet's source, never an arbitrary URL supplied in a broadcast.
                device.url = format!("http://{}:{PORT}", sender.ip());
                let mut peers = state.peers.write().await;
                peers.retain(|_, (_, seen)| seen.elapsed() < Duration::from_secs(12));
                if peers.len() < 128 {peers.insert(device.id.clone(), (device, Instant::now()));}
            }
        }
    }
}

async fn response_headers(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'self'; connect-src 'self' http:; img-src 'self' blob:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'"));
    response
}

fn router(state: Arc<AppState>) -> Router {
    let upload_cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::POST])
        .allow_headers([
            header::CONTENT_TYPE,
            header::HeaderName::from_static("x-thinkshare-key"),
        ]);
    Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/index.html")) }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../web/app.js"),
                )
            }),
        )
        .route("/api/status", get(status))
        .route("/api/join", post(sessions::join))
        .route("/api/nearby", get(sessions::nearby))
        .route("/api/pair/{id}", post(sessions::pair))
        .route("/inbox/{id}", get(sessions::download))
        .route("/api/devices", get(devices))
        .route("/api/files", get(files))
        .route("/api/upload", post(upload).layer(upload_cors))
        .route("/api/delete/{name}", delete(delete_file))
        .route("/api/share/{name}", post(share))
        .route("/s/{id}", get(shared_file))
        .route("/api/qr.svg", get(qr))
        .layer(DefaultBodyLimit::max(
            (MAX_FILE_SIZE + 1024 * 1024) as usize,
        ))
        .layer(axum::middleware::from_fn(response_headers))
        .with_state(state)
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let local = args.iter().any(|s| s == "--local");
    let bind = if local {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let listener = tokio::net::TcpListener::bind((bind, PORT))
        .await
        .map_err(|e| format!("Cannot listen on port {PORT}. Is ThinkShare already running? {e}"))?;
    let receive_dir = std::env::current_dir()?.join("ThinkShare-Received");
    fs::create_dir_all(&receive_dir).await?;
    let ip = if local {
        Ipv4Addr::LOCALHOST
    } else {
        local_ip_address::local_ip()
            .ok()
            .and_then(|ip| match ip {
                std::net::IpAddr::V4(addr) => Some(addr),
                _ => None,
            })
            .unwrap_or(Ipv4Addr::LOCALHOST)
    };
    let owner = key();
    let device = Device {
        name: hostname(),
        id: Uuid::new_v4().to_string(),
        url: format!("http://{ip}:{PORT}"),
    };
    let state = Arc::new(AppState {
        sessions: sessions::Sessions::new(&receive_dir, &owner, &device.id, &device.name),
        owner,
        guest: key(),
        receive_dir,
        peers: RwLock::default(),
        shares: RwLock::default(),
        device,
    });
    let dashboard = format!("http://127.0.0.1:{PORT}/#{}", state.owner);
    println!(
        "ThinkShare\nDashboard (private): {dashboard}\nUpload link: {}\nInbox: {}\nCtrl+C to stop.",
        state.pairing_url(),
        state.receive_dir.display()
    );
    let cleanup_state = state.clone();
    let cleanup = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            cleanup_state.sessions.cleanup(&cleanup_state.owner).await;
        }
    });
    let discovery = if !local {
        let peer_state = state.clone();
        Some(tokio::spawn(async move {
            if let Err(e) = discover(peer_state).await {
                eprintln!("Discovery unavailable: {e}");
            }
        }))
    } else {
        None
    };
    if !args.iter().any(|s| s == "--no-browser") {
        if let Err(e) = open::that(&dashboard) {
            eprintln!("Open the dashboard manually: {e}");
        }
    }
    let result = axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await;
    if let Some(task) = discovery {
        task.abort();
        let _ = task.await;
    }
    cleanup.abort();
    let _ = cleanup.await;
    result?;
    Ok(())
}
