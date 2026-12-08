//! Replays one domain's cases through the client and compares what it sent with what the PHP client sent.
//!
//! Written by hand. `table.rs` is generated and says only how a method is called with a case's arguments. Reading
//! the cases, building the client each one asks for and comparing the requests are here, so a change to how requests
//! are compared is one change and never a regeneration.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::{Map, Value};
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
pub struct Corpus {
    contract: u64,
    domain: String,
    cases: Vec<Case>,
    /// The methods no case could be written for, each with its reason. They are not replayed.
    #[serde(deserialize_with = "entries")]
    uncased: Vec<Uncased>,
}

/// A method the corpus holds no case for, and why: `{method, reason, detail}`, all three and nothing else, with a
/// method and a detail that say something.
///
/// Nothing replays the three. They are here so that an entry that is not one is refused: a file with no case stands
/// on its `uncased` entries alone, and neither `[null]` nor an entry whose method is `""` names a method.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Uncased {
    method: String,
    reason: Reason,
    detail: String,
}

/// Reads the `uncased` list. Each entry is read as an object first, because serde reads a struct from a list of its
/// members in order as well, and `["m", "emptyRecord", "d"]` is not `{method, reason, detail}`. An entry whose method
/// or detail is empty or blank is refused too: it names no method, or does not say why.
fn entries<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Uncased>, D::Error> {
    Vec::<Map<String, Value>>::deserialize(deserializer)?
        .into_iter()
        .map(|entry| {
            let entry: Uncased =
                serde_json::from_value(Value::Object(entry)).map_err(serde::de::Error::custom)?;

            if entry.method.trim().is_empty() {
                return Err(serde::de::Error::custom(
                    "the member `method` names no method",
                ));
            }

            if entry.detail.trim().is_empty() {
                return Err(serde::de::Error::custom("the member `detail` says nothing"));
            }

            Ok(entry)
        })
        .collect()
}

/// Why a method has no case. The list is closed (the contract, section 9).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Reason {
    PathArgumentType,
    PathValueReserved,
    TypeHasNoValue,
    RequiredCycle,
    EmptyRecord,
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

        Self::parse(&text, domain).unwrap_or_else(|fault| panic!("{} {fault}", path.display()))
    }

    /// Reads the text of a file of the corpus as the file of one domain. An error is what is wrong with the file,
    /// worded to follow the file's name.
    pub fn parse(text: &str, domain: &str) -> Result<Self, String> {
        let corpus: Self = serde_json::from_str(text)
            .map_err(|error| format!("is not a file of the corpus: {error}"))?;

        if corpus.contract != CONTRACT {
            return Err(format!(
                "is written for another version of the contract: {}, where this replay reads {CONTRACT}",
                corpus.contract
            ));
        }

        if corpus.domain != domain {
            return Err(format!(
                "holds the cases of another domain: {}",
                corpus.domain
            ));
        }

        if corpus.cases.is_empty() && corpus.uncased.is_empty() {
            return Err(
                "has no case and names no method without one, so it proves nothing".to_owned(),
            );
        }

        Ok(corpus)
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

/// A body as the corpus writes it. A JSON body keeps every number as it was written.
#[derive(Deserialize)]
#[serde(try_from = "Recorded")]
pub enum Expected {
    None,
    Json(Json),
    Multipart(Vec<Piece>),
}

/// A body as a file of the corpus holds it: its kind, and what that kind names and nothing else.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recorded {
    kind: Kind,
    #[serde(default, deserialize_with = "as_written")]
    json: Option<Box<RawValue>>,
    #[serde(default)]
    parts: Option<Vec<Piece>>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    None,
    Json,
    Multipart,
}

/// The JSON of a body, as text. Read as an `Option` it would take a body that is `null` for no body at all.
fn as_written<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(deserializer).map(Some)
}

impl TryFrom<Recorded> for Expected {
    type Error = String;

    fn try_from(recorded: Recorded) -> Result<Self, String> {
        match (recorded.kind, recorded.json, recorded.parts) {
            (Kind::None, None, None) => Ok(Self::None),
            (Kind::Json, Some(json), None) => Json::read(json.get()).map(Self::Json),
            (Kind::Multipart, None, Some(parts)) => Ok(Self::Multipart(parts)),
            (Kind::None, ..) => Err("a body of the kind `none` holds nothing else".to_owned()),
            (Kind::Json, ..) => {
                Err("a body of the kind `json` holds `json` and nothing else".to_owned())
            }
            (Kind::Multipart, ..) => {
                Err("a body of the kind `multipart` holds `parts` and nothing else".to_owned())
            }
        }
    }
}

/// One part of a multipart body. A part with a file name is the file.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    name: String,
    #[serde(default)]
    filename: Option<String>,
    content: String,
}

impl Expected {
    fn of(body: &Body) -> Self {
        match body {
            Body::None => Self::None,
            // The text is the one `Request::body_bytes` sends, so a sent number is read as it goes on the wire.
            Body::Json(json) => Self::Json(
                Json::read(&json.to_string()).expect("a JSON body the client wrote reads as JSON"),
            ),
            Body::Multipart(parts) => Self::Multipart(
                parts
                    .iter()
                    .map(|part| Piece {
                        name: part.name.clone(),
                        filename: part.file_name.clone(),
                        content: String::from_utf8_lossy(&part.content).into_owned(),
                    })
                    .collect(),
            ),
        }
    }

    /// Whether a sent body is this one: JSON by value, the parts of a multipart body in order.
    pub fn is(&self, sent: &Body) -> bool {
        match (self, Self::of(sent)) {
            (Self::None, Self::None) => true,
            (Self::Json(theirs), Self::Json(ours)) => ours == *theirs,
            (Self::Multipart(theirs), Self::Multipart(ours)) => ours == *theirs,
            _ => false,
        }
    }
}

impl fmt::Display for Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("none"),
            Self::Json(json) => write!(f, "json {json}"),
            Self::Multipart(parts) => write!(f, "multipart {parts:?}"),
        }
    }
}

/// A JSON value with every number as it was written. Two are equal when they are the same value: numbers by value
/// and exactly, the members of an object in any order, and an empty object is not an empty list.
///
/// `serde_json::Value` cannot be what is compared. It has rounded a number that has a fraction or an exponent to the
/// nearest `f64` by the time it can be asked, so `85.0000000000000001` has become `85`.
#[derive(Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(Decimal),
    String(String),
    Array(Vec<Json>),
    /// The members by name, so their order is no part of the value.
    Object(BTreeMap<String, Json>),
}

impl Json {
    /// Reads one JSON value. `serde_json` reads all of it but the numbers: it hands each value of an object or a
    /// list back as its text, and the text of a number is read by [`Decimal`].
    pub fn read(text: &str) -> Result<Self, String> {
        let text = text.trim_matches([' ', '\t', '\n', '\r']);

        match text.bytes().next() {
            Some(b'{') => serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(text)
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|(name, member)| Ok((name, Self::read(member.get())?)))
                .collect::<Result<_, String>>()
                .map(Self::Object),
            Some(b'[') => serde_json::from_str::<Vec<Box<RawValue>>>(text)
                .map_err(|error| error.to_string())?
                .iter()
                .map(|item| Self::read(item.get()))
                .collect::<Result<_, String>>()
                .map(Self::Array),
            Some(b'-' | b'0'..=b'9') => Decimal::read(text).map(Self::Number),
            _ => match serde_json::from_str(text).map_err(|error| error.to_string())? {
                Value::Null => Ok(Self::Null),
                Value::Bool(value) => Ok(Self::Bool(value)),
                Value::String(value) => Ok(Self::String(value)),
                other => Err(format!("{other} was read as no string, boolean or null")),
            },
        }
    }
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Bool(value) => write!(f, "{value}"),
            Self::Number(number) => f.write_str(&number.written),
            Self::String(value) => write!(f, "{}", Value::from(value.as_str())),
            Self::Array(items) => {
                f.write_str("[")?;

                for (index, item) in items.iter().enumerate() {
                    write!(f, "{}{item}", if index == 0 { "" } else { "," })?;
                }

                f.write_str("]")
            }
            Self::Object(members) => {
                f.write_str("{")?;

                for (index, (name, member)) in members.iter().enumerate() {
                    let name = Value::from(name.as_str());

                    write!(f, "{}{name}:{member}", if index == 0 { "" } else { "," })?;
                }

                f.write_str("}")
            }
        }
    }
}

/// A JSON number as the decimal it was written as. Two are equal when they are the same number, exactly: `2`, `2.0`
/// and `2e0` are one number, `-0` is `0`, and `9007199254740993` is not `9007199254740992.0`. No number is rounded to
/// compare it.
///
/// It is held as its digits and the power of ten of the last one, and never written out in full, so a number takes
/// no more room than its text whatever its exponent. An exponent an `i64` cannot hold is refused.
#[derive(Debug)]
pub struct Decimal {
    /// The number as it was written, which is how a difference shows it.
    written: String,
    negative: bool,
    /// The digits with no zero at either end. Zero has none.
    digits: String,
    /// The power of ten the last of the digits counts. Zero has zero.
    exponent: i64,
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Self) -> bool {
        self.negative == other.negative
            && self.digits == other.digits
            && self.exponent == other.exponent
    }
}

impl Decimal {
    /// Reads a number by the grammar of JSON: an optional `-`, a whole part with no leading zero, an optional
    /// fraction and an optional exponent.
    fn read(written: &str) -> Result<Self, String> {
        let malformed = || format!("{written} is not a JSON number");
        let digits =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());

        let unsigned = written.strip_prefix('-').unwrap_or(written);
        let (mantissa, power) = match unsigned.split_once(['e', 'E']) {
            Some((mantissa, power)) => (mantissa, Some(power)),
            None => (unsigned, None),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));

        if !digits(whole) || (whole.len() > 1 && whole.starts_with('0')) {
            return Err(malformed());
        }

        if mantissa.contains('.') && !digits(fraction) {
            return Err(malformed());
        }

        let unheld = || format!("the exponent of {written} is more than can be compared");
        let power = match power {
            None => 0,
            Some(power) if digits(power.strip_prefix(['+', '-']).unwrap_or(power)) => {
                power.parse::<i64>().map_err(|_| unheld())?
            }
            Some(_) => return Err(malformed()),
        };

        let every = format!("{whole}{fraction}");
        let ending = every.trim_end_matches('0');
        let significant = ending.trim_start_matches('0');

        if significant.is_empty() {
            return Ok(Self {
                written: written.to_owned(),
                negative: false,
                digits: String::new(),
                exponent: 0,
            });
        }

        // The last digit kept counts ten to the exponent, less one for each digit of the fraction, and one more
        // for each zero dropped from the end.
        let exponent = i64::try_from(fraction.len())
            .ok()
            .and_then(|fraction| power.checked_sub(fraction))
            .zip(i64::try_from(every.len() - ending.len()).ok())
            .and_then(|(power, dropped)| power.checked_add(dropped))
            .ok_or_else(unheld)?;

        Ok(Self {
            written: written.to_owned(),
            negative: written.starts_with('-'),
            digits: significant.to_owned(),
            exponent,
        })
    }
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
