//! API client for Splicewire.
//!
//! This file and [`runtime`] are written by hand. The services, inputs and types are generated from the API's
//! OpenAPI description into `src/api/` and are never edited there.
//!
//! ```no_run
//! use splicewire_connector::{Client, Method, Request};
//!
//! # async fn example() -> Result<(), splicewire_connector::Error> {
//! let client = Client::builder("https://api.example.test")
//!     .token("a-personal-access-token")
//!     .build()?;
//!
//! let mut request = Request::new(Method::Get, "/api/v1/tags");
//! request.query("page", &2_i64);
//!
//! let response = client.send(request).await?;
//! println!("{} {}", response.status, response.text());
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod runtime;

/// Compiles the README's examples with the doctests, so they cannot drift from the code.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use runtime::{
    Body, Client, ClientBuilder, Error, File, Found, Method, Part, Recorder, Refusal, Refused,
    Request, Response, Scalar, Transport, TransportError, TransportFuture,
};
