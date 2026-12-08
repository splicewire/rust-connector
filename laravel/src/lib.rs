//! Splicewire's API client inside a [Laravel Rust](https://laravel.com/rust) application.
//!
//! The client crate, `splicewire-connector`, sends through its own `reqwest` client, which Laravel's HTTP fake does
//! not see. This crate gives the client a transport that sends through Laravel's HTTP client instead, so a test of
//! the application fakes Splicewire with `laravel::http::client::fake()` and needs no network, and it gives the
//! application a service provider that builds the client from the environment.
//!
//! ```no_run
//! use laravel::Application;
//! use splicewire_connector_laravel::SplicewireServiceProvider;
//!
//! let app = Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(SplicewireServiceProvider);
//!     })
//!     .create();
//! # let _ = app;
//! ```
//!
//! A handler then takes the client as `Inject<splicewire_connector::Client>`.
//!
//! # What the transport keeps
//!
//! The client's own rules hold whatever the application's HTTP settings are:
//!
//! - **No redirect is followed.** A 3xx answer comes back as it is, with its `Location` header readable.
//! - **Each call sends one request.** The transport never asks Laravel to try again.
//! - **The limit is the client's**, 180 seconds unless `SPLICEWIRE_HTTP_TIMEOUT` says otherwise, in place of the 30
//!   seconds Laravel gives a request.
//!
//! The transport holds an HTTP client of its own to keep them, so the hooks and settings of the application's
//! default client do not apply to it. Requests carry the client's own `User-Agent`
//! ([`splicewire_connector::runtime::USER_AGENT`]) in place of Laravel's.
//!
//! # Where it may be used
//!
//! Laravel's HTTP client works inside the application: while it handles a request or runs a command, in
//! `Application::scope`, or in a task spawned with `laravel::task::spawn`. Anywhere else a call through the transport
//! returns a transport error.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fmt;
use std::time::Duration;

use laravel::config::{Config, Env, Section};
use laravel::container::{Container, Registrar};
use laravel::context::Context;
use laravel::foundation::ServiceProvider;
use laravel::http::Method;
use laravel::http::client::{self, reqwest};
use splicewire_connector::runtime::DEFAULT_TIMEOUT;
use splicewire_connector::{Client, Error, Request, Response, Transport, TransportFuture};

/// Compiles the README's examples with the doctests, so they cannot drift from the code.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

/// The package's settings, read from the environment. The names are the ones the PHP connector reads.
///
/// An application changes them in `with_config`:
///
/// ```no_run
/// use laravel::Application;
/// use splicewire_connector_laravel::{SplicewireConfig, SplicewireServiceProvider};
///
/// let app = Application::configure()
///     .with_providers(|providers| {
///         providers.add(SplicewireServiceProvider);
///     })
///     .with_config(|config, _| {
///         config.section_mut::<SplicewireConfig>().base_url = "https://acme.example.test".to_owned();
///     })
///     .create();
/// # let _ = app;
/// ```
#[derive(Clone, Section)]
pub struct SplicewireConfig {
    /// Where the API is, such as `https://api.example.test`. The application does not start without it.
    #[env("SPLICEWIRE_BASE_URL", required)]
    pub base_url: String,
    /// The bearer token. Without one the client sends no `Authorization` header.
    #[env("SPLICEWIRE_TOKEN")]
    pub token: Option<String>,
    /// How long a whole request may take, in seconds in the environment. The application does not boot with a limit
    /// of nothing.
    #[env("SPLICEWIRE_HTTP_TIMEOUT", seconds, default = 180)]
    pub timeout: Duration,
}

impl fmt::Debug for SplicewireConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SplicewireConfig")
            .field("base_url", &self.base_url)
            .field("token", &self.token.as_ref().map(|_| "set"))
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// The client for these settings, sending through Laravel's HTTP client.
///
/// # Errors
///
/// A configuration error when the base URL cannot be used, the token cannot be sent as a header, or the limit is not
/// longer than nothing.
pub fn client(config: &SplicewireConfig) -> Result<Client, Error> {
    let mut builder = Client::builder(&config.base_url);
    if let Some(token) = &config.token {
        builder = builder.token(token);
    }

    builder
        .transport(LaravelTransport::new(config.timeout)?)
        .build()
}

/// A transport for the client that sends through Laravel's HTTP client, so that Laravel's HTTP fake sees the request
/// and answers it.
///
/// The service provider installs one. Build one by hand for a client the provider does not build, such as a guest
/// client:
///
/// ```no_run
/// use splicewire_connector::Client;
/// use splicewire_connector_laravel::LaravelTransport;
///
/// # fn example() -> Result<(), splicewire_connector::Error> {
/// let guest = Client::builder("https://acme.example.test")
///     .guest_token("a-guest-token")
///     .transport(LaravelTransport::default())
///     .build()?;
/// # let _ = guest;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct LaravelTransport {
    client: client::Client,
}

impl LaravelTransport {
    /// A transport whose requests may each take `timeout`.
    ///
    /// # Errors
    ///
    /// A configuration error when `timeout` is not longer than nothing, which Laravel's HTTP client would read as no
    /// limit at all.
    pub fn new(timeout: Duration) -> Result<Self, Error> {
        if timeout.is_zero() {
            return Err(Error::config("the timeout has to be longer than nothing"));
        }

        Ok(Self {
            client: client::Client::new()
                .configure_transport(|transport| {
                    transport.redirect(reqwest::redirect::Policy::none())
                })
                .timeout(timeout),
        })
    }
}

impl Default for LaravelTransport {
    /// A transport with the client's own limit, 180 seconds.
    fn default() -> Self {
        Self::new(DEFAULT_TIMEOUT).expect("the client's default limit is longer than nothing")
    }
}

impl Transport for LaravelTransport {
    fn send(&self, request: Request) -> TransportFuture<'_> {
        Box::pin(async move {
            if Context::current().is_none() {
                return Err("Laravel's HTTP client can only be used inside the application: while it handles a \
                            request or runs a command, in `Application::scope`, or in a task spawned with \
                            `laravel::task::spawn`"
                    .into());
            }

            let method = Method::from_bytes(request.method().as_str().as_bytes())?;
            let mut outgoing = self.client.request(method, request.url());

            for (name, value) in request.headers() {
                outgoing = outgoing.header(name, value);
            }

            if let Some(content_type) = request.content_type() {
                outgoing = outgoing.body(request.body_bytes(), content_type);
            }

            // The transport's client never asks Laravel to treat a status as an error, so every answer is a response.
            let incoming = outgoing.send().await?;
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

            Ok(Response::new(
                incoming.status().as_u16(),
                headers,
                incoming.bytes().to_vec(),
            ))
        })
    }
}

/// Reads [`SplicewireConfig`] from the environment and gives the application one [`Client`] that sends through
/// Laravel's HTTP client.
///
/// The application does not start without `SPLICEWIRE_BASE_URL`, and it does not boot when the client cannot be built
/// from the settings.
#[derive(Debug, Default, Clone, Copy)]
pub struct SplicewireServiceProvider;

impl ServiceProvider for SplicewireServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(async |app: Container| {
            let config = app.config().section::<SplicewireConfig>();

            Ok(client(config)?)
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.resolve::<Client>().await?;

        Ok(())
    }
}
