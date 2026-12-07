//! The transport seam, and the default transport over `reqwest`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use super::error::TransportError;
use super::request::Request;
use super::response::Response;

/// What a transport returns: the response, or why the request did not complete.
pub type TransportFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Response, TransportError>> + Send + 'a>>;

/// Sends one built request and returns the response as it arrived.
///
/// A transport does not judge the status: a 404 is a response, not an error. It reads everything it needs from the
/// request: [`Request::method`], [`Request::url`], [`Request::headers`] and [`Request::body_bytes`]. A test or a
/// framework supplies its own with [`ClientBuilder::transport`](super::ClientBuilder::transport), and it then owns
/// the timeouts and the TLS settings too.
pub trait Transport: Send + Sync {
    /// Sends the request.
    fn send(&self, request: Request) -> TransportFuture<'_>;
}

impl<T: Transport + ?Sized> Transport for Arc<T> {
    fn send(&self, request: Request) -> TransportFuture<'_> {
        (**self).send(request)
    }
}

/// The default transport. `timeout` is set only for a caller's own `reqwest` client, whose timeouts are otherwise
/// left as the caller built them.
pub(crate) struct Reqwest {
    pub(crate) client: reqwest::Client,
    pub(crate) timeout: Option<Duration>,
}

impl Transport for Reqwest {
    fn send(&self, request: Request) -> TransportFuture<'_> {
        Box::pin(async move {
            let method = reqwest::Method::from_bytes(request.method().as_str().as_bytes())?;
            let mut outgoing = self.client.request(method, request.url());

            for (name, value) in request.headers() {
                outgoing = outgoing.header(name.as_str(), value.as_str());
            }

            if request.content_type().is_some() {
                outgoing = outgoing.body(request.body_bytes());
            }

            if let Some(timeout) = self.timeout {
                outgoing = outgoing.timeout(timeout);
            }

            let incoming = outgoing.send().await?;
            let status = incoming.status().as_u16();
            let headers = incoming
                .headers()
                .iter()
                .map(|(name, value)| {
                    (
                        name.as_str().to_owned(),
                        String::from_utf8_lossy(value.as_bytes()).into_owned(),
                    )
                })
                .collect();
            let body = incoming.bytes().await?.to_vec();

            Ok(Response::new(status, headers, body))
        })
    }
}
