//! Signs in, writes, reads, cleans up and is refused, against a server you name.
//!
//! The tests in `tests/` never use a network. This program does: it is the proof that the generated methods and the
//! runtime work against a real server. Run it against a fresh install or a worktree host, never a site that holds
//! real data, because it signs in and it creates and deletes one thread.
//!
//! ```text
//! SPLICEWIRE_BASE_URL=http://acme.example.localhost:8000 \
//! SPLICEWIRE_EMAIL=someone@example.test \
//! SPLICEWIRE_PASSWORD=... \
//! cargo run --example live_proof
//! ```
//!
//! `SPLICEWIRE_BASE_URL` is the host of the tenant the account belongs to. The program prints one line for each
//! step. It exits with 1 at the first step that does not hold and with 2 when a variable is missing. The token it
//! is given stays in memory: it is never printed, and neither is a response body.

use std::collections::BTreeMap;
use std::env;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use splicewire_connector::api::auth::CreateLoginInput;
use splicewire_connector::api::thread::{CreateThreadInput, ListThreadInput};
use splicewire_connector::{Client, Error, Response};

/// A well-formed id that no thread has.
const UNKNOWN_ID: &str = "00000000-0000-4000-8000-000000000000";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let settings = match Settings::from_env() {
        Ok(settings) => settings,
        Err(message) => {
            eprintln!("{message}");

            return ExitCode::from(2);
        }
    };

    match run(&settings).await {
        Ok(()) => {
            println!("ok        every step held");

            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("FAILED    {message}");

            ExitCode::FAILURE
        }
    }
}

/// Where to call and who to sign in as. It has no `Debug`, so the password cannot be printed by accident.
struct Settings {
    base_url: String,
    email: String,
    password: String,
}

impl Settings {
    fn from_env() -> Result<Self, String> {
        Ok(Self {
            base_url: required("SPLICEWIRE_BASE_URL")?,
            email: required("SPLICEWIRE_EMAIL")?,
            password: required("SPLICEWIRE_PASSWORD")?,
        })
    }
}

fn required(name: &str) -> Result<String, String> {
    match env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(format!(
            "set {name}: the top of examples/live_proof.rs says what it holds"
        )),
    }
}

async fn run(settings: &Settings) -> Result<(), String> {
    let anonymous = Client::builder(settings.base_url.as_str())
        .build()
        .map_err(|error| failed("build a client", &error))?;

    println!("server    {}", anonymous.base_url());

    // A call without a token is refused, and the refusal arrives as an error that holds the response.
    let outcome = anonymous
        .thread()
        .list_thread(ListThreadInput::default())
        .await;
    let response = refused("list threads without a token", outcome)?;
    expect_status("list threads without a token", &response, 401)?;
    println!("refused   GET    /splice/tower/threads, no token -> Error::Api, status 401");

    // Sign in through the generated method. The token is read out of the response and kept in memory.
    let credentials = json!({"email": settings.email, "password": settings.password});
    let response = anonymous
        .auth()
        .login(CreateLoginInput {
            credentials: Some(credentials),
        })
        .await
        .map_err(|error| failed("sign in", &error))?;
    let status = response.status;
    let token = response
        .string_at(Some("data.accessToken"), &[])
        .map_err(|error| failed("read the token", &error))?;
    println!("sign-in   POST   /api/v1/login -> status {status}, a token came back (not printed)");

    let client = Client::builder(settings.base_url.as_str())
        .token(token)
        .build()
        .map_err(|error| failed("build a client with the token", &error))?;

    // Write: create a thread, and read the typed record the server returns.
    let title = format!("live proof {}", seconds());
    let created = client
        .thread()
        .create_thread(CreateThreadInput {
            title: Some(title.clone()),
            ..Default::default()
        })
        .await
        .map_err(|error| failed("create a thread", &error))?;

    if created.title.as_deref() != Some(title.as_str()) {
        return Err(format!(
            "create a thread: sent the title {title:?}, got back {:?}",
            created.title
        ));
    }

    let id = created.id;
    println!("write     POST   /splice/tower/threads -> thread {id}, titled as sent");

    // Read: a typed list, filtered by a query argument, with the new thread in it.
    let listed = client
        .thread()
        .list_thread(filtered_by(&id))
        .await
        .map_err(|error| failed("list threads", &error))?;

    if !listed.iter().any(|thread| thread.id == id) {
        return Err(format!(
            "list threads: thread {id} is not among the {} returned",
            listed.len()
        ));
    }

    println!(
        "read      GET    /splice/tower/threads?filter[id]=<the new id> -> {} thread(s), the new one among them",
        listed.len()
    );

    // The same list for an id no thread has is empty, so the query argument reached the server.
    let listed = client
        .thread()
        .list_thread(filtered_by(UNKNOWN_ID))
        .await
        .map_err(|error| failed("list threads for an unknown id", &error))?;

    if !listed.is_empty() {
        return Err(format!(
            "list threads for an unknown id: expected none, got {}",
            listed.len()
        ));
    }

    println!("read      GET    /splice/tower/threads?filter[id]=<an unknown id> -> 0 threads");

    // Read: one record, through a method that returns the response as it arrived.
    let record = client
        .thread()
        .get_thread(&id)
        .await
        .map_err(|error| failed("get the thread", &error))?
        .value_at(Some("data"), &["id"])
        .map_err(|error| failed("read the thread", &error))?;

    if record.get("id").and_then(Value::as_str) != Some(id.as_str()) {
        return Err(format!("get the thread: the record is not thread {id}"));
    }

    println!("read      GET    /splice/tower/threads/{id} -> status 200, the same id");

    // Write: delete it, so a run leaves no thread behind. The token it signed in for stays until it expires.
    let deleted = client
        .thread()
        .delete_thread(&id)
        .await
        .map_err(|error| failed("delete the thread", &error))?;

    if deleted.id != id {
        return Err(format!(
            "delete the thread: the server named thread {}, not {id}",
            deleted.id
        ));
    }

    println!("write     DELETE /splice/tower/threads/{id} -> the deleted thread came back");

    // The deleted thread is refused, with the code the API gives for a record that is not there.
    let outcome = client.thread().get_thread(&id).await;
    let response = refused("get the deleted thread", outcome)?;
    expect_status("get the deleted thread", &response, 404)?;

    let code = response
        .value()
        .ok()
        .and_then(|body| body.pointer("/meta/code").cloned());

    if code.as_ref().and_then(Value::as_str) != Some("record_not_found") {
        return Err(format!(
            "get the deleted thread: expected the code record_not_found, got {code:?}"
        ));
    }

    println!(
        "refused   GET    /splice/tower/threads/{id} -> Error::Api, status 404, code record_not_found"
    );

    Ok(())
}

/// The list arguments that keep the threads with this id.
fn filtered_by(id: &str) -> ListThreadInput {
    ListThreadInput {
        filter: Some(BTreeMap::from([("id".to_owned(), id.to_owned())])),
        ..Default::default()
    }
}

/// The response of a call that had to be refused with an API error. A call that succeeded, or failed another way,
/// is a failed step.
fn refused<T>(step: &str, outcome: Result<T, Error>) -> Result<Response, String> {
    match outcome {
        Ok(_) => Err(format!(
            "{step}: the call succeeded, and it had to be refused"
        )),
        Err(Error::Api(response)) => Ok(response),
        Err(error) => Err(failed(step, &error)),
    }
}

fn expect_status(step: &str, response: &Response, status: u16) -> Result<(), String> {
    if response.status == status {
        Ok(())
    } else {
        Err(format!(
            "{step}: expected status {status}, got {}",
            response.status
        ))
    }
}

/// What went wrong in a step: the error, and the message and code the API gave when it answered with them. The
/// body itself is never printed, because a sign-in response holds a token.
fn failed(step: &str, error: &Error) -> String {
    let body = error.response().and_then(|response| response.value().ok());
    let said = |pointer: &str| {
        body.as_ref()
            .and_then(|body| body.pointer(pointer))
            .and_then(Value::as_str)
            .map(|text| format!(" [{text}]"))
            .unwrap_or_default()
    };

    format!("{step}: {error}{}{}", said("/message"), said("/meta/code"))
}

/// Seconds since 1970, to tell one run's thread from another's.
fn seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}
