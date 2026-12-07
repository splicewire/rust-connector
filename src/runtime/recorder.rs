//! A transport for tests: no network, every request kept.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value};

use super::request::Request;
use super::response::Response;
use super::transport::{Transport, TransportFuture};

/// A transport that sends nothing. It keeps every request it is given and answers each with the next queued answer,
/// or with `200` and an empty JSON object once the queue is empty.
///
/// ```
/// use std::sync::Arc;
/// use splicewire_connector::{Client, Recorder};
///
/// let recorder = Arc::new(Recorder::new());
/// let client = Client::builder("https://api.example.test")
///     .token("a-token")
///     .transport(recorder.clone())
///     .build()
///     .unwrap();
/// # let _ = client;
/// ```
#[derive(Debug, Default)]
pub struct Recorder {
    requests: Mutex<Vec<Request>>,
    answers: Mutex<VecDeque<Result<Response, String>>>,
}

impl Recorder {
    /// A recorder with no queued answer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues a response for the next request that has none.
    pub fn answer(&self, response: Response) -> &Self {
        locked(&self.answers).push_back(Ok(response));
        self
    }

    /// Queues a failure, as a request that did not complete.
    pub fn fail(&self, cause: impl Into<String>) -> &Self {
        locked(&self.answers).push_back(Err(cause.into()));
        self
    }

    /// Every request received so far, in order.
    pub fn requests(&self) -> Vec<Request> {
        locked(&self.requests).clone()
    }

    /// The request received last.
    pub fn last(&self) -> Option<Request> {
        locked(&self.requests).last().cloned()
    }
}

impl Transport for Recorder {
    fn send(&self, request: Request) -> TransportFuture<'_> {
        locked(&self.requests).push(request);

        let answer = locked(&self.answers)
            .pop_front()
            .unwrap_or_else(|| Ok(Response::with_json(200, &Value::Object(Map::new()))));

        Box::pin(async move { answer.map_err(Into::into) })
    }
}

/// A test that panicked while holding the lock leaves the data as it was, which is still what the next reader wants.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
