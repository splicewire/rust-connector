//! Replays one domain's cases through the client and compares what it sent with what the PHP client sent.
//!
//! Written by hand. `table.rs` is generated and says only how a method is called with a case's arguments. Reading
//! the cases, building the client each one asks for and comparing the requests are here, so a change to how requests
//! are compared is one change and never a regeneration.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Number, Value};
use splicewire_connector::runtime::{self, Body, Client, Recorder, Request};

/// The version of the contract the corpus is written for.
const CONTRACT: u64 = 1;

/// The base URL and the two tokens every case was recorded with.
const BASE_URL: &str = "https://corpus.example.test";
const TOKEN: &str = "corpus-token";
const GUEST_TOKEN: &str = "corpus-guest-token";

/// The headers that are compared. A client may send others.
const HEADERS: [&str; 4] = ["accept", "authorization", "content-type", "x-guest-token"];

/// What calling a method with a case comes to: the call was made, or the case could not be turned into one.
pub type Outcome = Result<Sent, Fault>;

/// A call that was made. What it returned is not compared, only what it sent.
pub struct Sent {
    /// Why the call failed, which is the only lead when it sent nothing.
    failure: Option<String>,
}

/// Why a case could not be turned into a call.
pub struct Fault(String);

/// The arguments of one case, by the names the API gives them. It keeps which of them were read, because an argument
/// the table never passes on would otherwise go unsent and unnoticed.
pub struct Given {
    arguments: Map<String, Value>,
    read: RefCell<BTreeSet<String>>,
}

// Which of these a table calls depends on the API: a client with no upload never reads a file.
#[allow(dead_code)]
impl Given {
    /// An argument the method cannot be called without.
    pub fn required<T: DeserializeOwned>(&self, name: &str) -> Result<T, Fault> {
        match self.optional(name)? {
            Some(value) => Ok(value),
            None => Err(Fault(format!(
                "the case gives no `{name}`, and the method requires one"
            ))),
        }
    }

    /// An argument the caller may leave out. A case that does not give it leaves it out.
    pub fn optional<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, Fault> {
        let Some(value) = self.take(name) else {
            return Ok(None);
        };

        if value.is_null() {
            return Err(Fault(format!(
                "the case gives `{name}` as null, which is neither a value nor leaving it out"
            )));
        }

        match serde_json::from_value(value) {
            Ok(value) => Ok(Some(value)),
            Err(error) => Err(Fault(format!(
                "the argument `{name}` is not a value of the type the method takes: {error}"
            ))),
        }
    }

    /// The file of an upload, which a case gives as its name and its content.
    pub fn file(&self, name: &str) -> Result<runtime::File, Fault> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Upload {
            filename: String,
            content: String,
        }

        let upload: Upload = self.required(name)?;

        Ok(runtime::File::new(upload.filename, upload.content))
    }

    fn of(arguments: &Map<String, Value>) -> Self {
        Self {
            arguments: arguments.clone(),
            read: RefCell::new(BTreeSet::new()),
        }
    }

    fn take(&self, name: &str) -> Option<Value> {
        self.read.borrow_mut().insert(name.to_owned());
        self.arguments.get(name).cloned()
    }

    fn unread(&self) -> Vec<&str> {
        let read = self.read.borrow();

        self.arguments
            .keys()
            .filter(|name| !read.contains(*name))
            .map(String::as_str)
            .collect()
    }
}

/// The value a method fixes one of its request's arguments to, from its JSON.
#[allow(dead_code)]
pub fn fixed<T: DeserializeOwned>(json: &str) -> Result<T, Fault> {
    serde_json::from_str(json).map_err(|error| {
        Fault(format!(
            "the fixed value {json} is not a value of the type the method takes: {error}"
        ))
    })
}

/// A call that was made. Most fail, because the recorder answers every request with an empty object.
pub fn sent<T>(result: Result<T, runtime::Error>) -> Outcome {
    Ok(Sent {
        failure: result.err().map(|error| error.to_string()),
    })
}

/// A case for a method the table has no arm for.
pub fn unknown(domain: &str, method: &str) -> Outcome {
    Err(Fault(format!(
        "the client has no method `{method}` of {domain} to call"
    )))
}

/// Replays every case of a domain and panics, naming each case that differs and how.
pub fn domain<F>(name: &str, call: F)
where
    F: AsyncFn(&Client, &str, &Given) -> Outcome,
{
    let corpus = Corpus::read(name);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime on the current thread builds");

    let failed: Vec<String> = corpus
        .cases
        .iter()
        .filter_map(|case| {
            let recorder = Arc::new(Recorder::new());
            let client = case.auth.client(recorder.clone());
            let given = Given::of(&case.arguments);
            let outcome = runtime.block_on(call(&client, &case.method, &given));
            let differences = differences(case, &given, outcome, &recorder.requests());

            (!differences.is_empty()).then(|| {
                format!(
                    "{} ({}):\n    {}",
                    case.id,
                    case.request,
                    differences.join("\n    ")
                )
            })
        })
        .collect();

    assert!(
        failed.is_empty(),
        "Cases of {name} that are not what the PHP client sends: {} of {}.\n\n{}\n",
        failed.len(),
        corpus.cases.len(),
        failed.join("\n\n"),
    );

    // Shown by `cargo test -- --show-output`, so that a count of cases is of cases that were compared.
    println!("{name}: {} cases replayed", corpus.cases.len());
}

/// How a replayed case differs from the recorded one. Empty when it does not.
fn differences(case: &Case, given: &Given, outcome: Outcome, requests: &[Request]) -> Vec<String> {
    let sent = match outcome {
        Ok(sent) => sent,
        Err(Fault(fault)) => return vec![fault],
    };

    let mut differences: Vec<String> = given
        .unread()
        .into_iter()
        .map(|name| format!("the case gives `{name}`, and the method was not called with it"))
        .collect();

    match requests {
        [request] => differences.extend(case.expect.differences(request)),
        [] => differences.push(match sent.failure {
            Some(failure) => format!("nothing was sent: {failure}"),
            None => "nothing was sent".to_owned(),
        }),
        _ => differences.push(format!("{} requests were sent", requests.len())),
    }

    differences
}

/// One file of the corpus.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Corpus {
    contract: u64,
    domain: String,
    cases: Vec<Case>,
    /// The methods no case could be written for, each with its reason. They are not replayed.
    uncased: Vec<Value>,
}

impl Corpus {
    fn read(domain: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("conformance")
            .join("cases")
            .join(format!("{domain}.json"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("the corpus file {} was not read: {error}", path.display())
        });
        let corpus: Self = serde_json::from_str(&text).unwrap_or_else(|error| {
            panic!("{} is not a file of the corpus: {error}", path.display())
        });

        assert_eq!(
            corpus.contract,
            CONTRACT,
            "{} is written for another version of the contract",
            path.display()
        );
        assert_eq!(
            corpus.domain,
            domain,
            "{} holds the cases of another domain",
            path.display()
        );
        assert!(
            !(corpus.cases.is_empty() && corpus.uncased.is_empty()),
            "{} has no case and names no method without one, so it proves nothing",
            path.display()
        );

        corpus
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    request: String,
    method: String,
    auth: Auth,
    arguments: Map<String, Value>,
    expect: Expect,
}

/// Who a case's request is sent as.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Auth {
    Bearer,
    Guest,
    None,
}

impl Auth {
    fn client(self, recorder: Arc<Recorder>) -> Client {
        let builder = Client::builder(BASE_URL).transport(recorder);
        let builder = match self {
            Self::Bearer => builder.token(TOKEN),
            Self::Guest => builder.guest_token(GUEST_TOKEN),
            Self::None => builder,
        };

        builder
            .build()
            .expect("a client that sends through a recorder builds")
    }
}

/// The request the PHP client put on the wire for a case.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: BTreeMap<String, String>,
    body: Expected,
}

impl Expect {
    fn differences(&self, sent: &Request) -> Vec<String> {
        let mut differences = Vec::new();

        if sent.method().as_str() != self.method {
            differences.push(differs("method", sent.method().as_str(), &self.method));
        }

        if sent.path() != self.path {
            differences.push(differs("path", sent.path(), &self.path));
        }

        // The pairs are compared as a multiset: their order is not part of the contract.
        let mut theirs = self.query.clone();
        let mut ours = sent.query_pairs().to_vec();
        theirs.sort();
        ours.sort();

        if ours != theirs {
            differences.push(differs("query", &pairs(&ours), &pairs(&theirs)));
        }

        for name in HEADERS {
            let ours = sent.header(name).map(|value| header(name, value));
            let theirs = self.headers.get(name).map(|value| header(name, value));

            if ours != theirs {
                differences.push(differs(
                    &format!("header {name}"),
                    ours.as_deref().unwrap_or("none"),
                    theirs.as_deref().unwrap_or("none"),
                ));
            }
        }

        if let Some(name) = self
            .headers
            .keys()
            .find(|name| !HEADERS.contains(&name.as_str()))
        {
            differences.push(format!(
                "the case records the header {name}, which is not compared"
            ));
        }

        if !self.body.is(sent.body()) {
            differences.push(differs(
                "body",
                &Expected::of(sent.body()).to_string(),
                &self.body.to_string(),
            ));
        }

        differences
    }
}

/// A body as the corpus writes it.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Expected {
    None,
    Json { json: Value },
    Multipart { parts: Vec<Piece> },
}

/// One part of a multipart body. A part with a file name is the file.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Piece {
    name: String,
    #[serde(default)]
    filename: Option<String>,
    content: String,
}

impl Expected {
    fn of(body: &Body) -> Self {
        match body {
            Body::None => Self::None,
            Body::Json(json) => Self::Json { json: json.clone() },
            Body::Multipart(parts) => Self::Multipart {
                parts: parts
                    .iter()
                    .map(|part| Piece {
                        name: part.name.clone(),
                        filename: part.file_name.clone(),
                        content: String::from_utf8_lossy(&part.content).into_owned(),
                    })
                    .collect(),
            },
        }
    }

    /// Whether a sent body is this one: JSON by decoded value, the parts of a multipart body in order.
    fn is(&self, sent: &Body) -> bool {
        match (self, Self::of(sent)) {
            (Self::None, Self::None) => true,
            (Self::Json { json: theirs }, Self::Json { json: ours }) => same(&ours, theirs),
            (Self::Multipart { parts: theirs }, Self::Multipart { parts: ours }) => ours == *theirs,
            _ => false,
        }
    }
}

impl std::fmt::Display for Expected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => f.write_str("none"),
            Self::Json { json } => write!(f, "json {json}"),
            Self::Multipart { parts } => write!(f, "multipart {parts:?}"),
        }
    }
}

/// Whether two decoded JSON values are the same: numbers by value, the members of an object in any order.
fn same(ours: &Value, theirs: &Value) -> bool {
    match (ours, theirs) {
        (Value::Number(ours), Value::Number(theirs)) => same_number(ours, theirs),
        (Value::Array(ours), Value::Array(theirs)) => {
            ours.len() == theirs.len()
                && ours
                    .iter()
                    .zip(theirs)
                    .all(|(ours, theirs)| same(ours, theirs))
        }
        (Value::Object(ours), Value::Object(theirs)) => {
            ours.len() == theirs.len()
                && ours
                    .iter()
                    .all(|(name, ours)| theirs.get(name).is_some_and(|theirs| same(ours, theirs)))
        }
        _ => ours == theirs,
    }
}

/// `2` and `2.0` are one number. Whole numbers are compared whole, so none is rounded on the way.
fn same_number(ours: &Number, theirs: &Number) -> bool {
    if let (Some(ours), Some(theirs)) = (ours.as_i64(), theirs.as_i64()) {
        return ours == theirs;
    }

    if let (Some(ours), Some(theirs)) = (ours.as_u64(), theirs.as_u64()) {
        return ours == theirs;
    }

    ours.as_f64() == theirs.as_f64()
}

/// A header as it is compared: `content-type` by its media type alone, every other by its whole value.
fn header(name: &str, value: &str) -> String {
    if name != "content-type" {
        return value.to_owned();
    }

    value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn pairs(pairs: &[(String, String)]) -> String {
    if pairs.is_empty() {
        return "none".to_owned();
    }

    pairs
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn differs(what: &str, ours: &str, theirs: &str) -> String {
    format!("{what}: sent {ours}; the PHP client sent {theirs}")
}
