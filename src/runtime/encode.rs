//! How a value is written into a path, a query string or a multipart part.

use serde::Serialize;
use serde_json::Value;

use super::error::Error;

/// A value with one spelling on the wire: a string as written, an integer in decimal, a boolean as `1` or `0`, a
/// float in its shortest form (`1.0` is `1`). A generated enum implements it with the value the API declares.
pub trait Scalar {
    /// The value as it is written into a path, a query string or a multipart part.
    fn wire(&self) -> String;
}

impl Scalar for str {
    fn wire(&self) -> String {
        self.to_owned()
    }
}

impl Scalar for String {
    fn wire(&self) -> String {
        self.clone()
    }
}

impl Scalar for i64 {
    fn wire(&self) -> String {
        self.to_string()
    }
}

impl Scalar for f64 {
    fn wire(&self) -> String {
        self.to_string()
    }
}

impl Scalar for bool {
    fn wire(&self) -> String {
        if *self { "1" } else { "0" }.to_owned()
    }
}

impl<T: Scalar + ?Sized> Scalar for &T {
    fn wire(&self) -> String {
        (**self).wire()
    }
}

/// A path argument, percent-encoded as one path segment.
///
/// An empty value, `.` and `..` are refused: a URL parser drops or resolves them, so the request would reach a
/// different path from the one the method names.
pub fn path_segment<S: Scalar + ?Sized>(value: &S) -> Result<String, Error> {
    let written = value.wire();

    if written.is_empty() || written == "." || written == ".." {
        return Err(Error::config(format!(
            "a path argument cannot be {written:?}: it would not be sent as one path segment"
        )));
    }

    Ok(percent_encode(&written))
}

/// An argument as a JSON value, for a body member.
pub fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<Value, Error> {
    serde_json::to_value(value).map_err(|error| {
        Error::config(format!("an argument could not be written as JSON: {error}"))
    })
}

/// Fixes an optional argument to the value a method binds.
///
/// An unset argument takes the bound value. One the caller set to the same value keeps it. One the caller set to
/// another value is a configuration error, so a method never sends something other than what it is named for.
pub fn bind<T: PartialEq>(
    name: &str,
    field: &mut Option<T>,
    value: impl Into<T>,
) -> Result<(), Error> {
    let value = value.into();

    if field.as_ref().is_some_and(|given| *given != value) {
        return Err(Error::config(format!(
            "{name} is fixed by this method and was set to another value"
        )));
    }

    *field = Some(value);

    Ok(())
}

/// Checks a required argument against the value a method binds.
///
/// The caller always gives a required argument, so it has to be the bound value. Any other value is a configuration
/// error.
pub fn bind_required<T: PartialEq>(
    name: &str,
    field: &T,
    value: impl Into<T>,
) -> Result<(), Error> {
    if *field != value.into() {
        return Err(Error::config(format!(
            "{name} is fixed by this method and was set to another value"
        )));
    }

    Ok(())
}

/// Percent-encodes every byte but the unreserved characters of RFC 3986.
pub(crate) fn percent_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    let mut encoded = String::with_capacity(value.len());

    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }

    encoded
}
