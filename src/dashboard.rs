//! The page and what it asks for over HTTPS: pairing, the list of devices, who watches, and the settings of this computer.
//!
//! A paired device sends its secret as `Authorization: Bearer SECRET`. Other websites cannot use this, not even to show a
//! code: browsers ask first before they send JSON or this header to another site, and nothing here answers that.
use crate::display;
use crate::server::Host;
use crate::settings::Settings;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;

/// Nothing from elsewhere, and no page of somebody else around it to steal clicks.
const POLICY: &str = "default-src 'self'; connect-src 'self' https:; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

pub fn routes(host: Arc<Host>) -> Router {
    let script = |text: &'static str| get(move || async move { ([(header::CONTENT_TYPE, "text/javascript")], text) });
    let image = ([(header::CONTENT_TYPE, "image/svg+xml")], include_str!("../web/icon.svg"));
    let font = (
        [(header::CONTENT_TYPE, "font/woff2")],
        include_bytes!("../web/fonts/readex-pro-latin.woff2"),
    );
    Router::new()
        .route("/", get(|| async { Html(include_str!("../web/index.html")) }))
        .route("/icon.svg", get(move || async move { image }))
        .route("/readex-pro.woff2", get(move || async move { font }))
        .route("/dashboard.js", script(include_str!("../web/dashboard.js")))
        .route("/stream.js", script(include_str!("../web/stream.js")))
        .route("/input.js", script(include_str!("../web/input.js")))
        .route("/clipboard.js", script(include_str!("../web/clipboard.js")))
        .route("/sound.js", script(include_str!("../web/sound.js")))
        .route("/settings.js", script(include_str!("../web/settings.js")))
        .route("/speaker.js", script(include_str!("../web/speaker.js")))
        .route("/way", get(way))
        .route("/api/status", get(status))
        .route("/api/settings", put(change_settings))
        .route("/api/code", post(show_code))
        .route("/api/devices", post(pair))
        .route("/api/devices/{id}", delete(remove))
        .layer(axum::middleware::map_response(async |mut answer: Response| {
            for (name, value) in [
                (header::CONTENT_SECURITY_POLICY, POLICY),
                (header::CACHE_CONTROL, "no-cache"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (HeaderName::from_static("cross-origin-resource-policy"), "same-origin"),
            ] {
                answer.headers_mut().insert(name, HeaderValue::from_static(value));
            }
            answer
        }))
        .with_state(host)
}

/// What went wrong, for the person at the page.
struct Problem(StatusCode, String);

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for Problem {
    fn from(error: anyhow::Error) -> Self {
        eprintln!("dashboard: {error:#}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, format!("{error:#}"))
    }
}

/// How to connect to the stream: the fingerprint of its certificate, and this computer's address in the network of whoever
/// asks. A name in the own network or in Tailscale's also stands for IPv6 addresses, and browsers may try only those for the
/// stream, while skylight listens on IPv4.
async fn way(State(host): State<Arc<Host>>, ConnectInfo(from): ConnectInfo<SocketAddr>) -> Json<Value> {
    Json(json!({ "fingerprint": *host.fingerprint.lock().unwrap(), "address": address_for(from) }))
}

/// Which of this computer's addresses it uses towards another one. Nothing is sent.
fn address_for(other: SocketAddr) -> Option<IpAddr> {
    let any: IpAddr = if other.is_ipv4() { [0u8; 4].into() } else { [0u16; 8].into() };
    let socket = UdpSocket::bind((any, 0)).ok()?;
    socket.connect(other).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// The id of the paired device that asks.
fn authorize(host: &Host, headers: &HeaderMap) -> Result<String, Problem> {
    let secret = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    let device = secret.and_then(|s| host.devices.find(s));
    Ok(device.ok_or(Problem(StatusCode::UNAUTHORIZED, "This device is not paired.".into()))?.id)
}

async fn status(State(host): State<Arc<Host>>, headers: HeaderMap) -> Result<Json<Value>, Problem> {
    let own = authorize(&host, &headers)?;
    let watching = host.watching();
    let mut devices = host.devices.all();
    devices.sort_by_key(|d| (d.id != own, std::cmp::Reverse(d.used)));
    let devices: Vec<_> = devices
        .iter()
        .map(|d| json!({ "id": d.id, "name": d.name, "paired": d.paired, "used": d.used, "own": d.id == own, "watching": watching.as_ref() == Some(&d.id) }))
        .collect();
    Ok(Json(
        json!({ "host": host.name, "virtual": host.is_virtual(), "devices": devices, "settings": host.settings.get() }),
    ))
}

async fn change_settings(State(host): State<Arc<Host>>, headers: HeaderMap, Json(new): Json<Settings>) -> Result<StatusCode, Problem> {
    authorize(&host, &headers)?;
    host.settings.set(new).map_err(|e| Problem(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Without any device, nobody could turn pairing on again.
fn check_pairing(host: &Host) -> Result<(), Problem> {
    if host.settings.get().pairing || host.devices.all().is_empty() {
        return Ok(());
    }
    let text = "New devices are turned off. Turn them on in the settings, on a device that is already paired.";
    Err(Problem(StatusCode::FORBIDDEN, text.into()))
}

/// So that only JSON is taken, see above.
#[derive(Deserialize)]
struct Nothing {}

async fn show_code(State(host): State<Arc<Host>>, Json(Nothing {}): Json<Nothing>) -> Result<StatusCode, Problem> {
    check_pairing(&host)?;
    let refuse = |error: anyhow::Error| Problem(StatusCode::TOO_MANY_REQUESTS, error.to_string());
    // Or somebody who only sees the lock screen could let a device in.
    if display::is_locked().await? {
        let text = "The computer is locked. Unlock it first, then show the code.";
        return Err(Problem(StatusCode::CONFLICT, text.into()));
    }
    let code = host.devices.code().map_err(refuse)?;
    let code = format!("{} {}", &code[..3], &code[3..]);
    println!("pairing code: {code}");
    notify(
        &format!("Pairing code: {code}"),
        "Enter it on the device that you want to pair. If that is not you, ignore this.",
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Candidate {
    code: String,
    name: String,
}

async fn pair(State(host): State<Arc<Host>>, Json(new): Json<Candidate>) -> Result<Json<Value>, Problem> {
    check_pairing(&host)?;
    let secret = host
        .devices
        .pair(&new.code, &new.name)
        .map_err(|e| Problem(StatusCode::FORBIDDEN, e.to_string()))?;
    let name = host.devices.find(&secret).map(|d| d.name).unwrap_or_default();
    eprintln!("paired: {name}");
    notify(&format!("{name} is paired"), "It can now see and control this computer.").await;
    Ok(Json(json!({ "secret": secret, "name": host.name })))
}

async fn remove(State(host): State<Arc<Host>>, headers: HeaderMap, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    authorize(&host, &headers)?;
    host.devices.remove(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Show something on the computer's screen. Without a program for that, it is still printed.
async fn notify(title: &str, text: &str) {
    // The text can hold markup in some of them, but a device's name is only in the title.
    let arguments = ["notify-send", "--app-name=skylight", "--expire-time=60000", "--", title, text];
    let show = crate::helper(&arguments).status();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), show).await;
}

#[cfg(test)]
mod tests {
    #[test]
    fn knows_its_address() {
        for address in ["127.0.0.1", "::1"] {
            let address: std::net::IpAddr = address.parse().unwrap();
            assert_eq!(super::address_for((address, 9).into()), Some(address));
        }
    }
}
