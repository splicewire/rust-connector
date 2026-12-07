//! API client for Splicewire.
//!
//! This file and [`runtime`] are written by hand. The services, inputs and types in [`api`] are generated from the
//! API's OpenAPI description and are never edited there.
//!
//! ```no_run
//! use splicewire_connector::Client;
//! use splicewire_connector::api::tags::ListTagInput;
//!
//! # async fn example() -> Result<(), splicewire_connector::Error> {
//! let client = Client::builder("https://api.example.test")
//!     .token("a-personal-access-token")
//!     .build()?;
//!
//! let input = ListTagInput {
//!     per_page: Some(50),
//!     ..Default::default()
//! };
//!
//! for tag in client.tags().list_tag(input).await? {
//!     println!("{} {}", tag.id, tag.name);
//! }
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod api;
pub mod runtime;

/// Compiles the README's examples with the doctests, so they cannot drift from the code.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use runtime::{
    Body, Client, ClientBuilder, Error, File, Found, Method, Part, Recorder, Refusal, Refused,
    Request, Response, Scalar, Transport, TransportError, TransportFuture,
};
