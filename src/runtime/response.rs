//! A response, and the ways a method reads its return value out of one.

use std::borrow::Cow;
use std::fmt;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::error::Error;

/// What a decode error says of a body that is not JSON. The decoder's own words are left out, here and wherever a
/// body is decoded: they quote the value the decoder stopped at, and a decode error's text never holds a value of
/// the response.
const NOT_JSON: &str = "the body is not JSON";

/// What a decode error says of a value that is JSON and is not a `T`: where the value is, and the type.
fn mismatch<T>(place: impl fmt::Display) -> String {
    format!("{place} does not decode as {}", std::any::type_name::<T>())
}

/// A response as it arrived: status, headers and body bytes. A method with no typed return gives the caller this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// The HTTP status.
    pub status: u16,
    /// The headers in the order they arrived. Read one with [`Response::header`].
    pub headers: Vec<(String, String)>,
    /// The body bytes.
    pub body: Vec<u8>,
}

impl Response {
    /// A response from its parts.
    pub fn new(status: u16, headers: Vec<(String, String)>, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers,
            body: body.into(),
        }
    }

    /// A response whose body is this JSON value, for a transport that answers without a network.
    pub fn with_json(status: u16, body: &Value) -> Self {
        Self::new(
            status,
            vec![("content-type".to_owned(), "application/json".to_owned())],
            body.to_string(),
        )
    }

    /// Whether the status is inside 200 to 299.
    pub fn is_success(&self) -> bool {
        (200..=299).contains(&self.status)
    }

    /// The first header with this name, whatever its case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The body as text. Bytes that are not UTF-8 are replaced.
    pub fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }

    /// The body as a JSON value. An empty body is an empty object, as it is in the PHP client.
    pub fn value(&self) -> Result<Value, serde_json::Error> {
        if self.body.is_empty() {
            return Ok(Value::Object(Map::new()));
        }

        serde_json::from_slice(&self.body)
    }

    /// The whole body decoded as `T`.
    pub fn decode<T: DeserializeOwned>(self) -> Result<T, Error> {
        let Ok(body) = self.value() else {
            return Err(self.undecodable(NOT_JSON));
        };

        T::deserialize(body).map_err(|_| self.undecodable(mismatch::<T>("the body")))
    }

    /// The record under the `data` envelope. A missing or null `data` is read as an empty object, as it is in the PHP
    /// client, so it decodes only to a record with no required member.
    pub fn data<T: DeserializeOwned>(self) -> Result<T, Error> {
        let data = match self.envelope() {
            Ok(Value::Null) => Value::Object(Map::new()),
            Ok(data) => data,
            Err(message) => return Err(self.undecodable(message)),
        };

        T::deserialize(data).map_err(|_| self.undecodable(mismatch::<T>("data")))
    }

    /// The list of records under the `data` envelope. A missing or null `data` is an empty list, as it is in the PHP
    /// client; a `data` that is anything but a list is a decode error.
    pub fn data_list<T: DeserializeOwned>(self) -> Result<Vec<T>, Error> {
        let items = match self.envelope() {
            Ok(Value::Null) => return Ok(Vec::new()),
            Ok(Value::Array(items)) => items,
            Ok(_) => return Err(self.undecodable("data is not a list")),
            Err(message) => return Err(self.undecodable(message)),
        };

        let mut records = Vec::with_capacity(items.len());

        for (index, item) in items.into_iter().enumerate() {
            match T::deserialize(item) {
                Ok(record) => records.push(record),
                Err(_) => {
                    return Err(self.undecodable(mismatch::<T>(format_args!("data[{index}]"))));
                }
            }
        }

        Ok(records)
    }

    /// Untyped JSON at a dotted path, or the whole body when there is no path.
    ///
    /// Every `required` member must be a non-empty string in the value, or this is a decode error. A value that is
    /// neither a list nor an object, a missing one included, is returned as an empty list, as it is in the PHP client.
    pub fn value_at(self, path: Option<&str>, required: &[&str]) -> Result<Value, Error> {
        Ok(self.found(path, required)?.json())
    }

    /// A string at a dotted path, or the whole body when there is no path. Anything but a non-empty string is a
    /// decode error, and so is a `required` member that is not a non-empty string.
    pub fn string_at(self, path: Option<&str>, required: &[&str]) -> Result<String, Error> {
        self.found(path, required)?.string()
    }

    /// The whole body, found for a projected return: check it with [`Found::requires`], then read it with
    /// [`Found::json`] or [`Found::string`]. A body that is not JSON is a decode error.
    pub fn find(self) -> Result<Found, Error> {
        match self.value() {
            Ok(value) => Ok(Found {
                response: self,
                value,
                place: None,
            }),
            Err(_) => Err(self.undecodable(NOT_JSON)),
        }
    }

    /// The value at a dotted path, found for a projected return. A path that leads nowhere finds null.
    pub fn find_at(self, path: &str) -> Result<Found, Error> {
        match self.value() {
            Ok(body) => Ok(Found {
                response: self,
                value: at(body, path),
                place: Some(path.to_owned()),
            }),
            Err(_) => Err(self.undecodable(NOT_JSON)),
        }
    }

    /// The value at `path`, or the body, once every required member has been checked.
    fn found(self, path: Option<&str>, required: &[&str]) -> Result<Found, Error> {
        let mut found = match path {
            Some(path) => self.find_at(path)?,
            None => self.find()?,
        };

        for member in required {
            found = found.requires(member)?;
        }

        Ok(found)
    }

    /// The `data` member of the body: null when the body is not an object or has none.
    fn envelope(&self) -> Result<Value, &'static str> {
        let mut body = self.value().map_err(|_| NOT_JSON)?;

        Ok(body.get_mut("data").map(Value::take).unwrap_or(Value::Null))
    }

    fn undecodable(self, message: impl Into<String>) -> Error {
        Error::Decode {
            response: self,
            message: message.into(),
        }
    }
}

/// A value found in a response by [`Response::find`] or [`Response::find_at`], before a method returns it.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    response: Response,
    value: Value,
    place: Option<String>,
}

impl Found {
    /// The same value, once `member` is known to hold a non-empty string in it. Anything else is a decode error.
    pub fn requires(self, member: &str) -> Result<Self, Error> {
        let held =
            matches!(self.value.get(member), Some(Value::String(string)) if !string.is_empty());

        if held {
            Ok(self)
        } else {
            Err(self.response.undecodable(format!(
                "the response requires a non-empty string at {member}"
            )))
        }
    }

    /// The value as untyped JSON. A value that is neither a list nor an object, a missing one included, is returned
    /// as an empty list, as it is in the PHP client.
    pub fn json(self) -> Value {
        match self.value {
            value @ (Value::Array(_) | Value::Object(_)) => value,
            _ => Value::Array(Vec::new()),
        }
    }

    /// The value as a string. Anything but a non-empty string is a decode error.
    pub fn string(self) -> Result<String, Error> {
        match self.value {
            Value::String(string) if !string.is_empty() => Ok(string),
            _ => {
                let place = self.place.as_deref().unwrap_or("the body");

                Err(self.response.undecodable(format!(
                    "the response requires a non-empty string at {place}"
                )))
            }
        }
    }
}

/// The value at a dotted path, null when the path leads nowhere. A member named by the whole path wins over the
/// dotted reading, and a segment that is a whole number indexes a list: the PHP client's rule.
fn at(mut value: Value, path: &str) -> Value {
    if let Some(member) = value
        .as_object_mut()
        .and_then(|object| object.get_mut(path))
    {
        return member.take();
    }

    for segment in path.split('.') {
        let next = match &mut value {
            Value::Object(object) => object.get_mut(segment).map(Value::take),
            Value::Array(items) => segment
                .parse::<usize>()
                .ok()
                .filter(|index| index.to_string() == segment)
                .and_then(|index| items.get_mut(index))
                .map(Value::take),
            _ => None,
        };

        match next {
            Some(found) => value = found,
            None => return Value::Null,
        }
    }

    value
}
