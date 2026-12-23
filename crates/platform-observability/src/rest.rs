//! The rest of a request that is answered before it has arrived.
//!
//! A refusal often needs no more than the head of a request. If the server then
//! closes the connection while the client is still sending, the client's system
//! throws the answer away, and a player sees a network error instead of the reason.
//! So the rest is read and forgotten before the answer goes out, within limits.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use tokio::sync::oneshot;

/// More than any route takes, so that who sends too much is told so.
const LONGEST: usize = 8 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(5);

/// The body as the service reads it. What it leaves goes to [`Rest`].
pub struct Arriving<S> {
    body: Option<S>,
    left: Option<oneshot::Sender<S>>,
}

/// What the service has not read.
pub struct Rest<S>(oneshot::Receiver<S>);

pub fn arriving<S>(body: S) -> (Arriving<S>, Rest<S>) {
    let (left, rest) = oneshot::channel();
    let arriving = Arriving {
        body: Some(body),
        left: Some(left),
    };
    (arriving, Rest(rest))
}

impl<S, B, E> Stream for Arriving<S>
where
    S: Stream<Item = Result<B, E>> + Unpin,
{
    type Item = Result<B, E>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(body) = self.body.as_mut() else {
            return Poll::Ready(None);
        };
        let part = body.poll_next_unpin(context);
        if matches!(part, Poll::Ready(None | Some(Err(_)))) {
            self.body = None;
        }
        part
    }
}

impl<S> Drop for Arriving<S> {
    fn drop(&mut self) {
        if let (Some(body), Some(left)) = (self.body.take(), self.left.take()) {
            // Nobody waits for it if the client has gone.
            let _ = left.send(body);
        }
    }
}

impl<S, B, E> Rest<S>
where
    S: Stream<Item = Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
{
    /// To be called once there is an answer, before it is sent.
    pub async fn forget(mut self) {
        // Nothing is there if all was read, or if the service still reads it.
        let Ok(mut body) = self.0.try_recv() else {
            return;
        };
        let read = async {
            let mut length = 0;
            while let Some(Ok(part)) = body.next().await {
                length += part.as_ref().len();
                if length > LONGEST {
                    break;
                }
            }
        };
        let _ = tokio::time::timeout(PATIENCE, read).await;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use axum::extract::DefaultBodyLimit;
    use axum::http::StatusCode;
    use axum::routing::post;
    use axum::Router;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    async fn server() -> std::net::SocketAddr {
        let app = Router::new()
            .route("/refused", post(|| async { StatusCode::UNAUTHORIZED }))
            .route(
                "/read",
                post(|body: String| async move { body.len().to_string() }),
            )
            .layer(DefaultBodyLimit::max(100_000));
        let server = axum::Server::bind(&([127, 0, 0, 1], 0).into())
            .serve(crate::http::observe(app).into_make_service());
        let address = server.local_addr();
        tokio::spawn(server);
        address
    }

    /// The first line of the answer to a request whose body comes after its head.
    async fn send(
        address: std::net::SocketAddr,
        path: &str,
        length: usize,
        sent: usize,
    ) -> std::io::Result<String> {
        let mut stream = TcpStream::connect(address).await?;
        let head = format!("POST {path} HTTP/1.1\r\nhost: x\r\ncontent-type: text/plain\r\ncontent-length: {length}\r\n\r\n");
        stream.write_all(head.as_bytes()).await?;
        // The service has its answer long before this.
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        for part in vec![b'x'; sent].chunks(16_384) {
            stream.write_all(part).await?;
        }
        let mut answer = vec![0; 200];
        let read = stream.read(&mut answer).await?;
        let answer = String::from_utf8_lossy(&answer[..read]).into_owned();
        Ok(answer.lines().next().unwrap_or("nothing").to_string())
    }

    #[tokio::test]
    async fn whoever_is_still_sending_gets_the_answer() {
        let address = server().await;
        for (path, length, status) in [
            ("/refused", 20, "401"),
            ("/refused", 85_000, "401"),
            ("/refused", 3_000_000, "401"),
            ("/nowhere", 85_000, "404"),
            ("/read", 85_000, "200"),
            ("/read", 3_000_000, "413"),
        ] {
            for _ in 0..5 {
                let answer = send(address, path, length, length).await;
                assert!(
                    answer.as_ref().is_ok_and(|line| line.contains(status)),
                    "{path} with {length}: {answer:?}"
                );
            }
        }
    }

    /// Who promises a body and sends none does not hold the service for long.
    #[tokio::test]
    async fn nobody_waits_long_for_the_rest() {
        let address = server().await;
        let start = Instant::now();
        let answer = send(address, "/refused", 85_000, 10).await.unwrap();
        assert!(answer.contains("401"), "{answer}");
        assert!(start.elapsed() < super::PATIENCE * 2);
    }
}
