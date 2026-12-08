//! The client: a base URL, a token and a transport.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use super::error::{Error, failure};
use super::request::Request;
use super::response::Response;
use super::transport::{Reqwest, Transport};

/// The default limit on a whole request, the PHP client's.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(180);

/// The default limit on connecting, the PHP client's.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The `User-Agent` of every request a client builds: the client's name and this crate's version. Without it a
/// request sent through `reqwest` would carry no `User-Agent` at all.
pub const USER_AGENT: &str = concat!("splicewire-rust-connector/", env!("CARGO_PKG_VERSION"));

/// The token a client sends. A client sends one kind or none, never both.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Auth {
    None,
    Bearer(String),
    Guest(String),
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Bearer(_) => "Bearer(…)",
            Self::Guest(_) => "Guest(…)",
        })
    }
}

/// A client for one base URL. It is cheap to clone, and every clone shares the transport.
#[derive(Clone)]
pub struct Client {
    base_url: String,
    auth: Auth,
    transport: Arc<dyn Transport>,
}

impl Client {
    /// Starts a client for the API at `base_url`.
    pub fn builder(base_url: impl Into<String>) -> ClientBuilder {
        ClientBuilder {
            base_url: base_url.into(),
            token: None,
            guest_token: None,
            transport: None,
            reqwest: None,
            timeout: None,
        }
    }

    /// A guest client: it sends `X-Guest-Token` and never a bearer token. The base URL is the tenant's own host.
    pub fn guest(
        tenant_base_url: impl Into<String>,
        guest_token: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::builder(tenant_base_url)
            .guest_token(guest_token)
            .build()
    }

    /// The base URL, without a trailing `/`.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Sends a request and returns the response as it arrived.
    ///
    /// It hands the request to the transport once. Whatever comes of that is what it returns: it does not send again
    /// after an error, a time limit or any status. A caller that wants another attempt calls again.
    ///
    /// A response outside 200 to 299 is an error: a refusal the request declares when the response matches one, an
    /// API error otherwise. Dropping the returned future cancels the request.
    pub async fn send(&self, request: Request) -> Result<Response, Error> {
        if request.path().contains('{') {
            return Err(Error::config(format!(
                "the path {} has an argument that was not given",
                request.path()
            )));
        }

        let request = request.prepared(&self.base_url, &self.auth);
        let refusals = request.refusals().to_vec();
        let response = self
            .transport
            .send(request)
            .await
            .map_err(Error::Transport)?;

        if response.is_success() {
            return Ok(response);
        }

        Err(failure(&refusals, response))
    }
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("base_url", &self.base_url)
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

/// Builds a [`Client`].
pub struct ClientBuilder {
    base_url: String,
    token: Option<String>,
    guest_token: Option<String>,
    transport: Option<Arc<dyn Transport>>,
    reqwest: Option<reqwest::Client>,
    timeout: Option<Duration>,
}

impl ClientBuilder {
    /// Sends `Authorization: Bearer <token>` with every request. Leave it out for a client with no token.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Makes this a guest client: it sends `X-Guest-Token: <token>` with every request.
    pub fn guest_token(mut self, guest_token: impl Into<String>) -> Self {
        self.guest_token = Some(guest_token.into());
        self
    }

    /// Replaces the default transport. The transport then owns the timeouts and the TLS settings.
    pub fn transport(mut self, transport: impl Transport + 'static) -> Self {
        self.transport = Some(Arc::new(transport));
        self
    }

    /// Sends through the caller's own `reqwest` client, with the timeouts it was built with.
    pub fn reqwest(mut self, client: reqwest::Client) -> Self {
        self.reqwest = Some(client);
        self
    }

    /// Limits a whole request. The default is 180 seconds, with 10 seconds to connect. A limit of nothing is refused
    /// when the client is built.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Builds the client, or says what is wrong with the settings.
    pub fn build(self) -> Result<Client, Error> {
        let base_url = base_url(&self.base_url)?;

        if self.timeout.is_some_and(|limit| limit.is_zero()) {
            return Err(Error::config("the timeout has to be longer than nothing"));
        }

        let auth = match (self.token, self.guest_token) {
            (Some(_), Some(_)) => {
                return Err(Error::config("a guest client never carries a bearer token"));
            }
            (Some(token), None) => Auth::Bearer(usable("bearer token", token)?),
            (None, Some(token)) => Auth::Guest(usable("guest token", token)?),
            (None, None) => Auth::None,
        };

        let transport: Arc<dyn Transport> = match (self.transport, self.reqwest) {
            (Some(_), Some(_)) => {
                return Err(Error::config(
                    "set a transport or a reqwest client, not both",
                ));
            }
            (Some(_), None) if self.timeout.is_some() => {
                return Err(Error::config(
                    "a custom transport owns its timeouts: set the timeout there",
                ));
            }
            (Some(transport), None) => transport,
            (None, Some(client)) => Arc::new(Reqwest {
                client,
                timeout: self.timeout,
            }),
            (None, None) => {
                // No redirect is followed. Following one would send a guest token on to whatever host the redirect
                // names, and would send a POST again as a GET. A 3xx comes back as it is, for the client to judge.
                let client = reqwest::Client::builder()
                    .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
                    .timeout(self.timeout.unwrap_or(DEFAULT_TIMEOUT))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(unbuilt)?;

                Arc::new(Reqwest {
                    client,
                    timeout: None,
                })
            }
        };

        Ok(Client {
            base_url,
            auth,
            transport,
        })
    }
}

/// The base URL without its trailing `/`, once it is known to be an absolute `http` or `https` URL with nothing after
/// the path. No error here repeats the URL, which may hold what the caller should not have put in it, and none
/// repeats the URL parser's own words: what a parser says of an input it refused is the parser's to choose.
fn base_url(given: &str) -> Result<String, Error> {
    let trimmed = given.trim().trim_end_matches('/');
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return Err(Error::config("the base URL is not a URL"));
    };

    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(Error::config("the base URL is not an http or https URL"));
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(Error::config(
            "the base URL cannot carry a user name or a password: the client sends a token",
        ));
    }

    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(Error::config(
            "the base URL cannot carry a query string or a fragment",
        ));
    }

    Ok(trimmed.to_owned())
}

/// The error for an HTTP client `reqwest` did not build. Why is `reqwest`'s to say, and an error's text is the
/// runtime's alone, so its words are left out.
fn unbuilt(_: reqwest::Error) -> Error {
    Error::config("the HTTP client could not be built")
}

/// A token that can be sent as a header value: not blank, and on one line.
fn usable(kind: &str, token: String) -> Result<String, Error> {
    if token.trim().is_empty() {
        return Err(Error::config(format!(
            "the {kind} is empty: leave it out for a client with no token"
        )));
    }

    if token.chars().any(char::is_control) {
        return Err(Error::config(format!(
            "the {kind} holds a control character"
        )));
    }

    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::unbuilt;

    /// No setting of this crate's builder makes `reqwest` refuse to build, so the refusal is made here: a user agent
    /// that cannot be a header value.
    #[test]
    fn a_client_reqwest_did_not_build_is_told_in_the_runtimes_words() {
        let refused = reqwest::Client::builder()
            .user_agent("made-up-secret\n")
            .build()
            .expect_err("reqwest builds no client whose user agent holds a line break");

        assert_eq!(
            unbuilt(refused).to_string(),
            "the client is set up wrongly: the HTTP client could not be built"
        );
    }
}
