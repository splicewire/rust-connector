//! A request: what a generated method builds, and what a transport is given.

use std::collections::BTreeMap;

use serde_json::Value;

use super::client::Auth;
use super::encode::{Scalar, percent_encode};
use super::error::Refusal;
use super::multipart::{self, Part};

/// The HTTP method of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `GET`
    Get,
    /// `POST`
    Post,
    /// `PUT`
    Put,
    /// `PATCH`
    Patch,
    /// `DELETE`
    Delete,
}

impl Method {
    /// The method as it is written on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// The body of a request, held as a value. The transport encodes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// No body, and no `Content-Type`.
    None,
    /// A JSON body: an object of the body arguments, or the one argument of a collapsed body.
    Json(Value),
    /// A multipart body, its parts in order.
    Multipart(Vec<Part>),
}

/// One request.
///
/// A generated method builds it from its arguments. [`Client::send`](super::Client::send) fills in the base URL and
/// the headers, and the transport receives it complete.
#[derive(Debug, Clone)]
pub struct Request {
    method: Method,
    path: String,
    query: Vec<(String, String)>,
    body: Body,
    refusals: Vec<Refusal>,
    base_url: String,
    headers: Vec<(String, String)>,
    boundary: Option<String>,
}

impl Request {
    /// A request for this method and path. The path starts at the API root (`/api/…`), and each argument in it has
    /// already been through [`path_segment`](super::path_segment).
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        let path = path.into();

        Self {
            method,
            path: if path.starts_with('/') {
                path
            } else {
                format!("/{path}")
            },
            query: Vec::new(),
            body: Body::None,
            refusals: Vec::new(),
            base_url: String::new(),
            headers: Vec::new(),
            boundary: None,
        }
    }

    /// Adds a query argument.
    pub fn query<S: Scalar + ?Sized>(&mut self, name: &str, value: &S) -> &mut Self {
        self.query.push((name.to_owned(), value.wire()));
        self
    }

    /// Adds a query argument when it has a value. An unset argument is not sent.
    pub fn query_opt<S: Scalar + ?Sized>(&mut self, name: &str, value: Option<&S>) -> &mut Self {
        if let Some(value) = value {
            self.query(name, value);
        }

        self
    }

    /// Adds a list as `name[0]=a&name[1]=b`. An empty list sends nothing.
    pub fn query_list<S: Scalar>(&mut self, name: &str, values: &[S]) -> &mut Self {
        for (index, value) in values.iter().enumerate() {
            self.query.push((format!("{name}[{index}]"), value.wire()));
        }

        self
    }

    /// Adds a family of query arguments as `prefix[key]=value`.
    pub fn query_family(&mut self, prefix: &str, values: &BTreeMap<String, String>) -> &mut Self {
        for (key, value) in values {
            self.query.push((format!("{prefix}[{key}]"), value.clone()));
        }

        self
    }

    /// Sets a JSON body.
    pub fn json(&mut self, body: Value) -> &mut Self {
        self.body = Body::Json(body);
        self.boundary = None;
        self
    }

    /// Sets a multipart body.
    pub fn multipart(&mut self, parts: Vec<Part>) -> &mut Self {
        self.body = Body::Multipart(parts);
        self.boundary = None;
        self
    }

    /// Declares a refusal the operation can answer with.
    pub fn refusal(&mut self, refusal: Refusal) -> &mut Self {
        self.refusals.push(refusal);
        self
    }

    /// The HTTP method.
    pub fn method(&self) -> Method {
        self.method
    }

    /// The path, with its arguments percent-encoded.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The query arguments as decoded name and value pairs, in the order they were added.
    pub fn query_pairs(&self) -> &[(String, String)] {
        &self.query
    }

    /// The body as a value.
    pub fn body(&self) -> &Body {
        &self.body
    }

    /// The refusals the operation declares.
    pub fn refusals(&self) -> &[Refusal] {
        &self.refusals
    }

    /// The headers to send, names in lower case. Empty until the client has filled them in.
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    /// The first header with this name, whatever its case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The URL to send to: the base URL, the path, and the query string percent-encoded. Before the client has filled
    /// in the base URL this is the path and the query string alone.
    pub fn url(&self) -> String {
        let mut url = format!("{}{}", self.base_url, self.path);

        for (index, (name, value)) in self.query.iter().enumerate() {
            url.push(if index == 0 { '?' } else { '&' });
            url.push_str(&percent_encode(name));
            url.push('=');
            url.push_str(&percent_encode(value));
        }

        url
    }

    /// The `Content-Type` of the body. A request with no body has none.
    pub fn content_type(&self) -> Option<String> {
        match &self.body {
            Body::None => None,
            Body::Json(_) => Some("application/json".to_owned()),
            Body::Multipart(parts) => Some(format!(
                "multipart/form-data; boundary={}",
                self.boundary_of(parts)
            )),
        }
    }

    /// The body as the bytes to send. A request with no body has none.
    pub fn body_bytes(&self) -> Vec<u8> {
        match &self.body {
            Body::None => Vec::new(),
            Body::Json(value) => value.to_string().into_bytes(),
            Body::Multipart(parts) => multipart::encode(parts, &self.boundary_of(parts)),
        }
    }

    /// The request as the transport receives it: the base URL, `Accept`, the client's token, and the body's
    /// `Content-Type`.
    pub(crate) fn prepared(mut self, base_url: &str, auth: &Auth) -> Self {
        self.base_url = base_url.to_owned();
        self.headers = vec![("accept".to_owned(), "application/json".to_owned())];

        match auth {
            Auth::None => {}
            Auth::Bearer(token) => {
                self.headers
                    .push(("authorization".to_owned(), format!("Bearer {token}")));
            }
            Auth::Guest(token) => {
                self.headers
                    .push(("x-guest-token".to_owned(), token.clone()));
            }
        }

        if let Body::Multipart(parts) = &self.body {
            self.boundary = Some(multipart::boundary(parts));
        }

        if let Some(content_type) = self.content_type() {
            self.headers.push(("content-type".to_owned(), content_type));
        }

        self
    }

    fn boundary_of(&self, parts: &[Part]) -> String {
        match &self.boundary {
            Some(boundary) => boundary.clone(),
            None => multipart::boundary(parts),
        }
    }
}
