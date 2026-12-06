//! Serves the metrics of an Uptime Kuma instance as plain HTTP.
//!
//! Uptime Kuma binds its web interface to the loopback interface of
//! the host it runs on, and `tailscale serve` publishes that interface
//! behind TLS. A scrape through serve must present the tailnet name in
//! TLS, which a cluster workload cannot do. This exporter closes that
//! gap: it reads the metrics over the loopback interface and serves
//! them as plain HTTP on an address the operator chooses. A Prometheus
//! server in a cluster reaches the exporter through a tailscale
//! operator egress service, with no TLS and no SNI check in the path.

use std::{env, io::Write, net::SocketAddr, time::Duration};

use axum::{
    Router,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};

/// The configuration of the exporter.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Config {
    /// The base URL of the Kuma instance. The exporter reads the
    /// metrics endpoint under this URL.
    kuma_url: String,
    /// The API key of the Kuma instance. Kuma disables basic
    /// authentication with the admin account as soon as any API key
    /// exists, so the key is the only credential that works. The key
    /// travels as the password of basic auth, with an empty user.
    api_key: String,
    /// The address this exporter listens on. Bind it to the tailnet
    /// address of the host.
    listen_addr: SocketAddr,
}

impl Config {
    /// Builds a configuration from name and value pairs.
    ///
    /// The tests drive this function directly, so it takes entries
    /// instead of reading the environment.
    fn build(entries: &[(String, String)]) -> Result<Self, String> {
        let value = |name: &str| -> Option<String> {
            entries
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let kuma_url = value("UKE_KUMA_URL")
            .ok_or_else(|| "UKE_KUMA_URL is not set: pass the base URL of Kuma".to_string())?;
        if !kuma_url.starts_with("http") {
            return Err("UKE_KUMA_URL must start with http".to_string());
        }
        let api_key = value("UKE_KUMA_API_KEY")
            .ok_or_else(|| "UKE_KUMA_API_KEY is not set: pass a Kuma API key".to_string())?;
        if api_key.is_empty() {
            return Err("UKE_KUMA_API_KEY is empty".to_string());
        }
        let listen_raw = value("UKE_LISTEN_ADDR").unwrap_or_else(|| "127.0.0.1:9108".to_string());
        let listen_addr: SocketAddr = listen_raw
            .parse()
            .map_err(|_| format!("UKE_LISTEN_ADDR is not a socket address: {listen_raw}"))?;
        Ok(Self {
            kuma_url: kuma_url.trim_end_matches('/').to_string(),
            api_key,
            listen_addr,
        })
    }

    /// Reads the configuration from the environment.
    fn from_env() -> Result<Self, String> {
        let entries: Vec<(String, String)> = env::vars().collect();
        Self::build(&entries)
    }
}

/// Answers with the health of the exporter itself.
async fn healthz() -> &'static str {
    "ok"
}

/// Reads the metrics from Kuma and serves them verbatim.
///
/// The exporter adds no metrics of its own: Kuma already exposes a
/// Prometheus endpoint, and the exporter only moves it to a listener
/// that a cluster can reach.
async fn metrics(State(state): State<AppState>) -> Response {
    let url = format!("{}/metrics", state.config.kuma_url);
    let request = state
        .client
        .get(url)
        .basic_auth("", Some(state.config.api_key.as_str()))
        .send()
        .await;
    let response = match request {
        Ok(response) => response,
        Err(error) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                format!("upstream error: {error}"),
            )
                .into_response();
        }
    };
    let status =
        StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let body = response.text().await.unwrap_or_default();
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        body,
    )
        .into_response()
}

/// The state the handlers share.
#[derive(Clone)]
struct AppState {
    config: Config,
    client: reqwest::Client,
}

impl AppState {
    /// Creates the state from a configuration.
    fn new(config: Config) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self { config, client }
    }
}

/// Builds the router of the exporter.
fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/metrics", get(metrics))
        .with_state(state)
}

/// Reports a startup error and stops the process.
fn fail(message: &str) -> ! {
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "configuration error: {message}");
    std::process::exit(1);
}

#[tokio::main]
async fn main() {
    let config = Config::from_env().unwrap_or_else(|message| fail(&message));
    let listener = tokio::net::TcpListener::bind(config.listen_addr)
        .await
        .unwrap_or_else(|error| fail(&format!("cannot bind {}: {error}", config.listen_addr)));
    let state = AppState::new(config.clone());
    let app = router(state);
    let local = axum::serve(listener, app).with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    });
    if let Err(error) = local.await {
        fail(&format!("server error: {error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    fn entry(name: &str, value: &str) -> (String, String) {
        (name.to_string(), value.to_string())
    }

    #[test]
    fn builds_from_complete_entries() {
        let config = Config::build(&[
            entry("UKE_KUMA_URL", "http://127.0.0.1:3001/"),
            entry("UKE_KUMA_API_KEY", "uk1_example"),
            entry("UKE_LISTEN_ADDR", "100.115.104.42:9108"),
        ]);
        assert!(config.is_ok());
        let config = config.expect("checked above");
        assert_eq!(config.kuma_url, "http://127.0.0.1:3001");
        assert_eq!(
            config.listen_addr,
            "100.115.104.42:9108".parse().expect("valid address")
        );
    }

    #[test]
    fn defaults_the_listen_address() {
        let config = Config::build(&[
            entry("UKE_KUMA_URL", "http://127.0.0.1:3001"),
            entry("UKE_KUMA_API_KEY", "uk1_example"),
        ]);
        assert!(config.is_ok());
        let config = config.expect("checked above");
        assert_eq!(config.listen_addr.port(), 9108);
    }

    #[test]
    fn rejects_a_missing_api_key() {
        let config = Config::build(&[entry("UKE_KUMA_URL", "http://127.0.0.1:3001")]);
        assert!(config.is_err());
    }

    #[test]
    fn rejects_an_url_without_a_scheme() {
        let config = Config::build(&[
            entry("UKE_KUMA_URL", "127.0.0.1:3001"),
            entry("UKE_KUMA_API_KEY", "uk1_example"),
        ]);
        assert!(config.is_err());
    }
}
