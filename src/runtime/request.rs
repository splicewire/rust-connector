//! A request: what a generated method builds, and what a transport is given.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

use super::client::{Auth, USER_AGENT};
use super::encode::{Scalar, path_segment, percent_encode, to_json};
use super::error::{Error, Refusal};
use super::multipart::{self, File, Part};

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
    /// A request for this method and path. The path starts at the API root (`/api/…`). An argument in it is either
    /// already through [`path_segment`](super::path_segment), or written as `{name}` and filled in with
    /// [`Request::path_arg`].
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

    /// Writes a path argument in place of `{name}`, percent-encoded as one path segment.
    ///
    /// An empty value, `.` and `..` are a configuration error, and so is a name the path does not hold.
    pub fn path_arg<S: Scalar + ?Sized>(
        &mut self,
        name: &str,
        value: &S,
    ) -> Result<&mut Self, Error> {
        let placeholder = format!("{{{name}}}");

        if !self.path.contains(&placeholder) {
            return Err(Error::config(format!(
                "the path {} has no argument {name}",
                self.path
            )));
        }

        let segment = path_segment(value)?;
        self.path = self.path.replace(&placeholder, &segment);

        Ok(self)
    }

    /// Adds a query argument.
    pub fn query<S: Scalar + ?Sized>(&mut self, name: &str, value: &S) -> &mut Self {
        self.query.push((name.to_owned(), value.wire()));
        self
    }

    /// Adds a query argument when it has a value. An unset argument is not sent.
    pub fn query_opt<S: Scalar>(&mut self, name: &str, value: &Option<S>) -> &mut Self {
        if let Some(value) = value {
            self.query(name, value);
        }

        self
    }

    /// Adds a query argument, or the default the API declares for it when it is unset.
    pub fn query_or<S: Scalar, D: Scalar + ?Sized>(
        &mut self,
        name: &str,
        value: &Option<S>,
        default: &D,
    ) -> &mut Self {
        match value {
            Some(value) => self.query(name, value),
            None => self.query(name, default),
        }
    }

    /// Adds a list when it has a value, as [`Request::query_list`] does. An unset list sends nothing.
    pub fn query_list_opt<S: Scalar>(&mut self, name: &str, values: &Option<Vec<S>>) -> &mut Self {
        if let Some(values) = values {
            self.query_list(name, values);
        }

        self
    }

    /// Adds a family when it has a value, as [`Request::query_family`] does. An unset family sends nothing.
    pub fn query_family_opt(
        &mut self,
        prefix: &str,
        values: &Option<BTreeMap<String, String>>,
    ) -> &mut Self {
        if let Some(values) = values {
            self.query_family(prefix, values);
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

    /// Sets one member of a JSON object body. A body that is not an object yet becomes one. An unset optional value
    /// (`None`) is sent as `null`, because every body argument is a member, always.
    pub fn member<T: Serialize + ?Sized>(
        &mut self,
        name: &str,
        value: &T,
    ) -> Result<&mut Self, Error> {
        let value = to_json(value)?;
        let mut members = match std::mem::replace(&mut self.body, Body::None) {
            Body::Json(Value::Object(members)) => members,
            _ => Map::new(),
        };

        members.insert(name.to_owned(), value);

        Ok(self.json(Value::Object(members)))
    }

    /// Sets a member, or the default the API declares for it when it is unset.
    pub fn member_or<T: Serialize, D: Serialize + ?Sized>(
        &mut self,
        name: &str,
        value: &Option<T>,
        default: &D,
    ) -> Result<&mut Self, Error> {
        match value {
            Some(value) => self.member(name, value),
            None => self.member(name, default),
        }
    }

    /// Sets a member, or its unset value given as JSON text (`[]` for a list the API reads as empty).
    pub fn member_or_json<T: Serialize>(
        &mut self,
        name: &str,
        value: &Option<T>,
        default: &str,
    ) -> Result<&mut Self, Error> {
        match value {
            Some(value) => self.member(name, value),
            None => self.member(name, &unset(default)?),
        }
    }

    /// Sets a collapsed body: the one argument is the body, sent as given.
    pub fn payload<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<&mut Self, Error> {
        let value = to_json(value)?;

        Ok(self.json(value))
    }

    /// Sets a collapsed body, or its unset value given as JSON text.
    pub fn payload_or_json<T: Serialize>(
        &mut self,
        value: &Option<T>,
        default: &str,
    ) -> Result<&mut Self, Error> {
        match value {
            Some(value) => self.payload(value),
            None => self.payload(&unset(default)?),
        }
    }

    /// Adds the file of an upload as a multipart part, under its own file name.
    pub fn file(&mut self, name: &str, file: File) -> &mut Self {
        self.push(Part::file(name, file))
    }

    /// Adds a scalar as a multipart part.
    pub fn part<S: Scalar + ?Sized>(&mut self, name: &str, value: &S) -> &mut Self {
        self.push(Part::text(name, value))
    }

    /// Adds a scalar as a multipart part when it has a value. An unset one is left out.
    pub fn part_opt<S: Scalar>(&mut self, name: &str, value: &Option<S>) -> &mut Self {
        if let Some(value) = value {
            self.part(name, value);
        }

        self
    }

    /// Adds a scalar as a multipart part, or the default the API declares for it when it is unset.
    pub fn part_or<S: Scalar, D: Scalar + ?Sized>(
        &mut self,
        name: &str,
        value: &Option<S>,
        default: &D,
    ) -> &mut Self {
        match value {
            Some(value) => self.part(name, value),
            None => self.part(name, default),
        }
    }

    /// Adds a list as one multipart part per element, all under the same name. An empty list adds nothing.
    pub fn part_list<S: Scalar>(&mut self, name: &str, values: &[S]) -> &mut Self {
        for value in values {
            self.part(name, value);
        }

        self
    }

    /// Adds a list as [`Request::part_list`] does when it has a value. An unset list adds nothing.
    pub fn part_list_opt<S: Scalar>(&mut self, name: &str, values: &Option<Vec<S>>) -> &mut Self {
        if let Some(values) = values {
            self.part_list(name, values);
        }

        self
    }

    /// Adds a list of JSON values as one multipart part per element. A string is written as it is and a whole number
    /// in decimal. Any other value has no one spelling in a part, and is a configuration error.
    pub fn part_values(&mut self, name: &str, values: &[Value]) -> Result<&mut Self, Error> {
        for value in values {
            let written = match value {
                Value::String(string) => string.clone(),
                Value::Number(number) if number.is_i64() || number.is_u64() => number.to_string(),
                other => {
                    return Err(Error::config(format!(
                        "the part {name} cannot hold {other}: a part is a string or a whole number"
                    )));
                }
            };

            self.part(name, &written);
        }

        Ok(self)
    }

    /// Adds a list of JSON values as [`Request::part_values`] does when it has a value. An unset list adds nothing.
    pub fn part_values_opt(
        &mut self,
        name: &str,
        values: &Option<Vec<Value>>,
    ) -> Result<&mut Self, Error> {
        match values {
            Some(values) => self.part_values(name, values),
            None => Ok(self),
        }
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

    /// The request as the transport receives it: the base URL, `Accept`, the client's name in `User-Agent`, the
    /// client's token, and the body's `Content-Type`.
    pub(crate) fn prepared(mut self, base_url: &str, auth: &Auth) -> Self {
        self.base_url = base_url.to_owned();
        self.headers = vec![
            ("accept".to_owned(), "application/json".to_owned()),
            ("user-agent".to_owned(), USER_AGENT.to_owned()),
        ];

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

    fn push(&mut self, part: Part) -> &mut Self {
        let mut parts = match std::mem::replace(&mut self.body, Body::None) {
            Body::Multipart(parts) => parts,
            _ => Vec::new(),
        };

        parts.push(part);

        self.multipart(parts)
    }

    fn boundary_of(&self, parts: &[Part]) -> String {
        match &self.boundary {
            Some(boundary) => boundary.clone(),
            None => multipart::boundary(parts),
        }
    }
}

/// An unset value written as JSON text, as a value.
fn unset(default: &str) -> Result<Value, Error> {
    serde_json::from_str(default)
        .map_err(|error| Error::config(format!("the unset value {default} is not JSON: {error}")))
}
