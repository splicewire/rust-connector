//! The hand-written half of the client: how a request is built, sent and read.
//!
//! Nothing here is generated and nothing here knows an operation. The generated services build a [`Request`], hand it
//! to [`Client::send`] and read the [`Response`] with one of its decoding methods.

#![warn(missing_docs)]

mod client;
mod encode;
mod error;
mod multipart;
mod recorder;
mod request;
mod response;
mod transport;

pub use client::{Client, ClientBuilder, DEFAULT_CONNECT_TIMEOUT, DEFAULT_TIMEOUT, USER_AGENT};
pub use encode::{Scalar, bind, bind_required, path_segment, to_json};
pub use error::{Error, Refusal, Refused, TransportError};
pub use multipart::{File, Part};
pub use recorder::Recorder;
pub use request::{Body, Method, Request};
pub use response::{Found, Response};
pub use transport::{Transport, TransportFuture};
