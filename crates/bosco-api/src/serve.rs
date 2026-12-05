//! The HTTP/1 accept loop. `axum::serve` has no header-read deadline and no bound on its
//! graceful shutdown, so a client that stalls its headers could hold a connection (and a
//! `docker stop`) forever. Node closes such requests after 60 s; this does the same.

use std::future::Future;
use std::time::Duration;

use axum::Router;
use axum::extract::ConnectInfo;
use hyper::Request;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tower::ServiceExt;
use tracing::warn;

/// Node's `server.headersTimeout`.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(60);
/// Shutdown waits this long for in-flight requests, within Docker's 10 s stop grace.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(8);

/// Serves `app` until `shutdown` resolves, then drains connections for at most `grace`.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    shutdown: impl Future<Output = ()>,
    header_read_timeout: Duration,
    grace: Duration,
) {
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(header_read_timeout);
    let graceful = GracefulShutdown::new();
    tokio::pin!(shutdown);
    loop {
        let (stream, peer) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(source) => {
                    // EMFILE and friends are transient: back off instead of spinning.
                    warn!("could not accept a connection: {source}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        // The peer address, for the public routes' write limit per client IP.
        let service = TowerToHyperService::new(app.clone().map_request(
            move |mut request: Request<Incoming>| {
                request.extensions_mut().insert(ConnectInfo(peer));
                request
            },
        ));
        let connection = builder.serve_connection(TokioIo::new(stream), service);
        let watched = graceful.watch(connection);
        tokio::spawn(async move {
            // A client reset or a timed-out header read ends only its own connection.
            if let Err(source) = watched.await {
                tracing::debug!("connection ended: {source}");
            }
        });
    }
    drop(listener);
    if tokio::time::timeout(grace, graceful.shutdown())
        .await
        .is_err()
    {
        warn!("shutdown: connections still open after {grace:?}, closing them");
    }
}
