//! Multipart bodies: the parts a request holds and the bytes they become.

use super::encode::Scalar;

/// A file to upload. It carries its own file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// The file name the API is told.
    pub name: String,
    /// The file's bytes.
    pub content: Vec<u8>,
    /// The media type, when the caller knows it. Without one the part is sent as `application/octet-stream`.
    pub content_type: Option<String>,
}

impl File {
    /// A file from its name and bytes.
    pub fn new(name: impl Into<String>, content: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            content: content.into(),
            content_type: None,
        }
    }

    /// The same file with this media type.
    pub fn with_content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }
}

/// One part of a multipart body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The part's name. A list is several parts with the same name.
    pub name: String,
    /// The file name, for a file part.
    pub file_name: Option<String>,
    /// The part's media type, for a file part.
    pub content_type: Option<String>,
    /// The part's bytes.
    pub content: Vec<u8>,
}

impl Part {
    /// A part holding one scalar in its wire spelling: a boolean is `1` or `0`.
    pub fn text<S: Scalar + ?Sized>(name: impl Into<String>, value: &S) -> Self {
        Self {
            name: name.into(),
            file_name: None,
            content_type: None,
            content: value.wire().into_bytes(),
        }
    }

    /// A part holding a file under its own file name.
    pub fn file(name: impl Into<String>, file: File) -> Self {
        Self {
            name: name.into(),
            file_name: Some(file.name),
            content_type: Some(
                file.content_type
                    .unwrap_or_else(|| "application/octet-stream".to_owned()),
            ),
            content: file.content,
        }
    }
}

/// A boundary that occurs in no part. It is the first free name in a fixed series, so the same parts always encode
/// to the same bytes.
pub(crate) fn boundary(parts: &[Part]) -> String {
    let mut attempt = 0_u64;

    loop {
        let candidate = format!("splicewire-boundary-{attempt:04}");
        let needle = candidate.as_bytes();
        let taken = parts.iter().any(|part| {
            holds(&part.content, needle)
                || holds(part.name.as_bytes(), needle)
                || part
                    .file_name
                    .as_deref()
                    .is_some_and(|name| holds(name.as_bytes(), needle))
                || part
                    .content_type
                    .as_deref()
                    .is_some_and(|kind| holds(kind.as_bytes(), needle))
        });

        if !taken {
            return candidate;
        }

        attempt += 1;
    }
}

/// The parts as a `multipart/form-data` body.
pub(crate) fn encode(parts: &[Part], boundary: &str) -> Vec<u8> {
    let size = parts
        .iter()
        .map(|part| part.content.len() + 160)
        .sum::<usize>()
        + boundary.len()
        + 8;
    let mut body = Vec::with_capacity(size);

    for part in parts {
        body.extend_from_slice(b"--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        body.extend_from_slice(quoted(&part.name).as_bytes());
        body.push(b'"');

        if let Some(file_name) = &part.file_name {
            body.extend_from_slice(b"; filename=\"");
            body.extend_from_slice(quoted(file_name).as_bytes());
            body.push(b'"');
        }

        body.extend_from_slice(b"\r\n");

        if let Some(content_type) = &part.content_type {
            body.extend_from_slice(b"Content-Type: ");
            body.extend_from_slice(one_line(content_type).as_bytes());
            body.extend_from_slice(b"\r\n");
        }

        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(&part.content);
        body.extend_from_slice(b"\r\n");
    }

    body.extend_from_slice(b"--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(b"--\r\n");

    body
}

fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// A name or a file name as it is written between the quotes of a `Content-Disposition` header: the three characters
/// that would end the value are percent-encoded, as browsers do.
fn quoted(value: &str) -> String {
    value
        .replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// A header value with its control characters dropped, so it cannot start a new header line.
fn one_line(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .collect()
}
