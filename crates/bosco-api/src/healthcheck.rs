//! `bosco-api healthcheck`: the Docker image's HEALTHCHECK (the runtime image has no shell and no
//! Node). GETs `/api/health` on `HOST` and `PORT` from the process environment, as the Node
//! one-liner of the previous image did, and exits 0 on a 2xx answer, 1 otherwise.

use std::process::ExitCode;
use std::time::Duration;

/// Below the image's `HEALTHCHECK --timeout`, so a hung API reports unhealthy, not killed.
const TIMEOUT: Duration = Duration::from_secs(4);

/// The health URL for `HOST` and `PORT`: 127.0.0.1 and 3000 when blank, an IPv6 literal in
/// brackets. `0.0.0.0` and `::` are kept: on Linux they reach the local listener.
fn health_url(host: Option<&str>, port: Option<&str>) -> String {
    // Trimmed, as `validate_env` reads them; a blank value falls back, as `||` did.
    let host = host
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .unwrap_or("127.0.0.1");
    let port = port
        .map(str::trim)
        .filter(|port| !port.is_empty())
        .unwrap_or("3000");
    if host.contains(':') {
        format!("http://[{host}]:{port}/api/health")
    } else {
        format!("http://{host}:{port}/api/health")
    }
}

/// Whether `url` answers 2xx within [`TIMEOUT`].
async fn is_healthy(url: &str) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .timeout(TIMEOUT)
        // The local listener: never through an HTTP_PROXY an operator sets for Google.
        .no_proxy()
        // A redirect would leave the local listener: report it unhealthy instead.
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return false;
    };
    client
        .get(url)
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
}

/// The process entry point.
pub fn main() -> ExitCode {
    let url = health_url(
        std::env::var("HOST").ok().as_deref(),
        std::env::var("PORT").ok().as_deref(),
    );
    let healthy = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .is_ok_and(|runtime| runtime.block_on(is_healthy(&url)));
    if healthy {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::http::StatusCode;
    use axum::routing::get;

    use super::*;

    #[test]
    fn defaults_to_the_ipv4_loopback_and_port_3000() {
        assert_eq!(health_url(None, None), "http://127.0.0.1:3000/api/health");
        assert_eq!(
            health_url(Some(""), Some("")),
            "http://127.0.0.1:3000/api/health"
        );
    }

    #[test]
    fn trims_values_as_the_environment_validation_does() {
        assert_eq!(
            health_url(Some(" ::1 "), Some(" 3001 ")),
            "http://[::1]:3001/api/health"
        );
        assert_eq!(
            health_url(Some("  "), None),
            "http://127.0.0.1:3000/api/health"
        );
    }

    #[test]
    fn brackets_ipv6_literals() {
        assert_eq!(
            health_url(Some("::1"), Some("3001")),
            "http://[::1]:3001/api/health"
        );
        assert_eq!(health_url(Some("::"), None), "http://[::]:3000/api/health");
    }

    #[test]
    fn keeps_ipv4_and_names_as_they_are() {
        assert_eq!(
            health_url(Some("0.0.0.0"), None),
            "http://0.0.0.0:3000/api/health"
        );
        assert_eq!(
            health_url(Some("bosco.internal"), Some("8080")),
            "http://bosco.internal:8080/api/health"
        );
    }

    /// Serves `/api/health` with `status` on a free loopback port; answers its health URL.
    async fn serve_health(status: StatusCode) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = Router::new().route("/api/health", get(move || async move { status }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        health_url(Some("127.0.0.1"), Some(&port.to_string()))
    }

    #[tokio::test]
    async fn a_2xx_answer_is_healthy() {
        let url = serve_health(StatusCode::OK).await;
        assert!(is_healthy(&url).await, "200 on /api/health");
    }

    #[tokio::test]
    async fn an_error_answer_is_unhealthy() {
        let url = serve_health(StatusCode::SERVICE_UNAVAILABLE).await;
        assert!(!is_healthy(&url).await, "503 on /api/health");
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = Router::new()
            .route(
                "/api/health",
                get(|| async { axum::response::Redirect::to("/ok") }),
            )
            .route("/ok", get(|| async { StatusCode::OK }));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let url = health_url(Some("127.0.0.1"), Some(&port.to_string()));
        assert!(!is_healthy(&url).await, "303 to a 200 elsewhere");
    }

    #[tokio::test]
    async fn another_path_is_not_the_health_route() {
        let url = serve_health(StatusCode::OK).await;
        let wrong = url.replace("/api/health", "/api/healthz");
        assert!(!is_healthy(&wrong).await, "404 off the health route");
    }

    #[tokio::test]
    async fn a_connection_closed_without_an_answer_is_unhealthy() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                drop(socket);
            }
        });
        assert!(
            !is_healthy(&health_url(None, Some(&port))).await,
            "closed connection"
        );
    }

    #[tokio::test]
    async fn a_malformed_port_is_unhealthy() {
        assert!(
            !is_healthy(&health_url(None, Some("not-a-port"))).await,
            "bad PORT"
        );
    }
}
