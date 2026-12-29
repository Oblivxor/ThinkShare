use super::{AppState, DENIED, Error, FileInfo, IO_ERROR, MISSING, key, send_path};
use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::RwLock;

const ONLINE: Duration = Duration::from_secs(20);
const SESSION: Duration = Duration::from_secs(3600);
const EXPIRED: Error = (
    StatusCode::CONFLICT,
    "That device is offline or no longer paired.",
);

struct Browser {
    id: String,
    name: String,
    seen: Instant,
    paired: HashSet<String>,
    inbox: Vec<FileInfo>,
}

#[derive(Serialize)]
struct Nearby {
    id: String,
    name: String,
    paired: bool,
    online: bool,
}

pub struct Sessions {
    browsers: RwLock<HashMap<String, Browser>>,
    staging: PathBuf,
}

impl Sessions {
    pub fn new(folder: &std::path::Path, owner: &str, id: &str, name: &str) -> Self {
        let host = Browser {
            id: id.to_owned(),
            name: name.to_owned(),
            seen: Instant::now(),
            paired: HashSet::new(),
            inbox: Vec::new(),
        };
        Self {
            browsers: RwLock::new(HashMap::from([(owner.to_owned(), host)])),
            staging: folder.join(format!(".session-{}", key())),
        }
    }

    pub async fn identify(
        &self,
        state: &AppState,
        addr: SocketAddr,
        headers: &HeaderMap,
    ) -> Result<String, Error> {
        let secret = headers
            .get("x-thinkshare-key")
            .and_then(|v| v.to_str().ok())
            .ok_or(DENIED)?;
        if secret == state.owner && !state.is_owner(addr, headers) {
            return Err(DENIED);
        }
        let mut browsers = self.browsers.write().await;
        let current = browsers.get_mut(secret).ok_or(DENIED)?;
        current.seen = Instant::now();
        Ok(current.id.clone())
    }

    pub async fn cleanup(&self, owner: &str) {
        let mut browsers = self.browsers.write().await;
        let mut expired = HashSet::new();
        browsers.retain(|secret, browser| {
            if secret == owner || browser.seen.elapsed() < SESSION {
                return true;
            }
            expired.insert(browser.id.clone());
            for file in &browser.inbox {
                if let Some(id) = &file.delivery {
                    let _ = std::fs::remove_file(self.staging.join(id));
                }
            }
            false
        });
        for browser in browsers.values_mut() {
            browser.paired.retain(|id| !expired.contains(id));
        }
    }

    pub async fn check_target(&self, sender: &str, target: &str) -> Result<(), Error> {
        let browsers = self.browsers.read().await;
        let from = browsers.values().find(|b| b.id == sender).ok_or(DENIED)?;
        if !from.paired.contains(target)
            || !browsers
                .values()
                .any(|b| b.id == target && b.seen.elapsed() < ONLINE)
        {
            return Err(EXPIRED);
        }
        Ok(())
    }

    pub async fn deliver(
        &self,
        target: &str,
        file: &std::path::Path,
        name: &str,
        size: u64,
    ) -> Result<(), Error> {
        let id = key();
        tokio::fs::create_dir_all(&self.staging)
            .await
            .map_err(|_| IO_ERROR)?;
        let mut browsers = self.browsers.write().await;
        let recipient = browsers
            .values_mut()
            .find(|b| b.id == target)
            .ok_or(EXPIRED)?;
        // Publish only after the complete upload has reached disk.
        std::fs::hard_link(file, self.staging.join(&id)).map_err(|_| IO_ERROR)?;
        recipient.inbox.insert(
            0,
            FileInfo {
                name: name.to_owned(),
                size,
                delivery: Some(id),
                modified: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
            },
        );
        Ok(())
    }

    pub async fn inbox(&self, id: &str) -> Result<Vec<FileInfo>, Error> {
        let browsers = self.browsers.read().await;
        let browser = browsers.values().find(|b| b.id == id).ok_or(DENIED)?;
        Ok(browser.inbox.clone())
    }
}

impl Drop for Sessions {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.staging);
    }
}

#[derive(Deserialize)]
pub struct Join {
    name: String,
}

pub async fn join(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(input): Json<Join>,
) -> Result<Json<serde_json::Value>, Error> {
    if !headers
        .get("x-thinkshare-key")
        .is_some_and(|v| v == &state.guest)
    {
        return Err(DENIED);
    }
    let secret = key();
    let id = key();
    let label = match input.name.as_str() {
        "Android" | "iPhone" | "iPad" | "Windows" | "Mac" | "Linux" => input.name.as_str(),
        _ => "Browser",
    };
    let name = format!("{label} · {}", &id[..4]);
    let mut browsers = state.sessions.browsers.write().await;
    if browsers.len() >= 128 {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "Too many connected devices.",
        ));
    }
    browsers.insert(
        secret.clone(),
        Browser {
            id,
            name,
            seen: Instant::now(),
            paired: HashSet::new(),
            inbox: Vec::new(),
        },
    );
    Ok(Json(serde_json::json!({"key": secret})))
}

pub async fn nearby(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Error> {
    let id = state.sessions.identify(&state, addr, &headers).await?;
    let browsers = state.sessions.browsers.read().await;
    let current = browsers.values().find(|b| b.id == id).ok_or(DENIED)?;
    let mut devices = Vec::new();
    for browser in browsers.values().filter(|b| b.id != id) {
        let online = browser.seen.elapsed() < ONLINE;
        let paired = current.paired.contains(&browser.id);
        if online || paired {
            devices.push(Nearby {
                id: browser.id.clone(),
                name: browser.name.clone(),
                online,
                paired,
            });
        }
    }
    devices.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(
        serde_json::json!({"name": current.name, "devices": devices}),
    ))
}

pub async fn pair(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(target): Path<String>,
) -> Result<StatusCode, Error> {
    let id = state.sessions.identify(&state, addr, &headers).await?;
    let mut browsers = state.sessions.browsers.write().await;
    if id == target
        || !browsers
            .values()
            .any(|b| b.id == target && b.seen.elapsed() < ONLINE)
    {
        return Err(EXPIRED);
    }
    for browser in browsers.values_mut() {
        if browser.id == id {
            browser.paired.insert(target.clone());
        }
        if browser.id == target {
            browser.paired.insert(id.clone());
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn download(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, Error> {
    let browsers = state.sessions.browsers.read().await;
    let name = browsers
        .values()
        .flat_map(|b| &b.inbox)
        .find(|f| f.delivery.as_deref() == Some(&id))
        .ok_or(MISSING)?
        .name
        .clone();
    drop(browsers);
    send_path(state.sessions.staging.join(id), &name).await
}
