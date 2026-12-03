#![allow(clippy::unwrap_used)]

use std::time::Duration;

use axum::Router;
use axum::routing::get;
use bosco_api::serve::serve;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

async fn start(
    header_timeout: Duration,
    grace: Duration,
) -> (u16, oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stopped) = oneshot::channel::<()>();
    let app = Router::new().route("/ping", get(|| async { "pong" }));
    let task = tokio::spawn(async move {
        serve(
            listener,
            app,
            async {
                stopped.await.ok();
            },
            header_timeout,
            grace,
        )
        .await;
    });
    (port, stop, task)
}

#[tokio::test]
async fn a_complete_request_is_answered() {
    let (port, stop, task) = start(Duration::from_secs(5), Duration::from_secs(1)).await;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream
        .write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    stop.send(()).unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn a_stalled_header_read_is_closed_after_the_timeout() {
    let (port, stop, task) = start(Duration::from_millis(200), Duration::from_secs(1)).await;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream
        .write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\n")
        .await
        .unwrap();
    let mut rest = Vec::new();
    let closed = tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut rest)).await;
    assert!(closed.is_ok(), "the server kept a stalled connection open");
    stop.send(()).unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn shutdown_ends_within_the_grace_even_with_a_stalled_connection() {
    let (port, stop, task) = start(Duration::from_secs(60), Duration::from_millis(300)).await;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream
        .write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    stop.send(()).unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(3), task).await;
    assert!(ended.is_ok(), "shutdown waited on a stalled connection");
}
