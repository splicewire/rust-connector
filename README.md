# splicewire/rust-connector

The Rust API client for Splicewire. The crate is `splicewire-connector`; in code it is
`splicewire_connector`.

The crate has two halves:

- `src/runtime/` is written by hand: the client, its transport, the request and the response.
- `src/api/` is generated from the platform's OpenAPI spec, by the same build that generates
  `splicewire/laravel-connector`. It holds one module per domain, with its types, enums and
  refusals.

`MANIFEST.json` lists the generated files and says which version of the contract they were written
to.

`conformance/cases/` holds the requests the PHP client, `splicewire/laravel-connector`'s generated
half, puts on the wire: for each method, the arguments of a few calls and the request each one
sent. The tests in `tests/conformance/` make the same calls with this crate and compare.

Both halves follow one set of rules, the client contract in `splicewire/laravel-beam`:
`docs/go-and-rust-client-contract.md`. The Go client, `splicewire/go-connector`, follows the same
contract.

## Install

The crate is not on crates.io yet. Until it is, name this repository in `Cargo.toml`:

```toml
[dependencies]
splicewire-connector = { git = "https://github.com/splicewire/rust-connector" }
```

A release is the version in `Cargo.toml`, with a tag `vX.Y.Z` on the same commit. The client sends
it in `User-Agent`. Before `1.0.0`, a release that breaks a caller raises the middle number.

## Use

Each domain of the API is a service on the client. A method takes the path arguments in order,
then one input value when the operation has a body or query arguments:

```rust
use splicewire_connector::api::tags::ListTagInput;
use splicewire_connector::{Client, Error};

async fn tags(token: &str) -> Result<(), Error> {
    let client = Client::builder("https://api.example.test").token(token).build()?;

    let input = ListTagInput {
        per_page: Some(50),
        ..Default::default()
    };

    for tag in client.tags().list_tag(input).await? {
        println!("{} {}", tag.id, tag.name);
    }

    Ok(())
}
```

An optional member left as `None` is not sent, or is sent as the default the API documents. An
input with a required member has `new(…)` in place of `Default`.

Every request also has a function in its module that returns it unsent, so a caller can read or
change a request before sending it. A request the generated half does not cover is built by hand:

```rust
use splicewire_connector::api::tags::{self, ListTagInput};
use splicewire_connector::{Client, Error, Method, Request};

async fn raw(client: &Client) -> Result<(), Error> {
    let request = tags::list_tag(ListTagInput::default())?;
    let response = client.send(request).await?;
    println!("{} {}", response.status, response.text());

    let mut request = Request::new(Method::Get, "/beam/taxonomy/tags");
    request.query("page", &2_i64);
    client.send(request).await?;

    Ok(())
}
```

A guest client talks to one tenant's host with a guest token and never sends a bearer token:

```rust
use splicewire_connector::{Client, Error};

fn guest(guest_token: &str) -> Result<Client, Error> {
    Client::guest("https://acme.example.test", guest_token)
}
```

## What a caller can rely on

- **One token.** A bearer client sends `Authorization: Bearer <token>`. A guest client sends
  `X-Guest-Token: <token>`. No client sends both, and a blank token is refused when the client is
  built.
- **Errors.** `send` returns an error for every response outside 200 to 299. `Error::Api` holds the
  response. `Error::Refusal` holds the response and the decoded body of a refusal the operation
  declares; read it with `error.refusal::<T>()`. `Error::Transport` holds the cause when the request
  did not complete. `Error::Decode` holds the response when its body could not be read as the type
  a method returns. `Error::Config` says what is wrong with a client or an argument before
  anything is sent.
- **An error's text is safe to log.** The client writes all of it, for `{}` and for `{:?}` alike,
  so `unwrap` and `expect` print no more than a log line does. It never holds a token, a response
  body or a value from one, a base URL that was refused, or the words of another library's error.
  An API error and a refusal print the status: `the API answered 500` and `Api { status: 500 }`.
  A decode error says where the body could not be read and as which type, such as
  `data[3] does not decode as <the Rust type>` or `the body is not JSON`. A transport error reads
  `the request did not complete`, followed by `: it timed out` or `: the connection was not made`
  when `reqwest` says so. The response is what `error.response()` returns, and a transport
  error's cause is what `source()` returns: printing either is your choice. A configuration error
  is about your own argument and may quote it, but never a token or a base URL.
- **Timeouts.** A request may take 180 seconds, with 10 seconds to connect. Change the first with
  `.timeout(duration)`; a limit of nothing is refused. Dropping the future cancels the request.
- **Your own HTTP client.** `.reqwest(client)` sends through a `reqwest::Client` you built.
  `.transport(transport)` replaces the transport altogether; a custom transport owns its timeouts.
- **No redirect is followed** by the client this crate builds. A 3xx comes back as `Error::Api`
  with its `Location` header readable. Following one would send a guest token on to whatever host
  the redirect names, and would send a `POST` again as a `GET`. A client you pass with `.reqwest`
  keeps its own behaviour.
- **TLS** is verified by the client this crate builds, and no setting turns that off. A client you
  pass with `.reqwest` keeps its own settings.
- **The client names itself.** Every request carries `User-Agent: splicewire-rust-connector/<version>`,
  which is `runtime::USER_AGENT`, through your own `reqwest` client or transport too. Without it a
  request would carry no `User-Agent`, and the API names a sign-in token after the one that asked
  for it.
- **A call is sent once.** `send` hands the request to the transport one time and returns what
  happened. It does not send again after an error, a time limit or any status, `Retry-After`
  included, and no setting makes it. A write sent twice is two writes; call again when you want
  another attempt. `reqwest` under it writes a request again on another connection only when the
  first could not have delivered it to the server. It never writes again a request the server may
  have received.

## Test your own code without a network

`Recorder` is a transport that keeps every request and answers from a queue. Inside an async test:

```rust
use std::sync::Arc;

use serde_json::json;
use splicewire_connector::{Client, Method, Recorder, Request, Response};

async fn lists_tags() {
    let recorder = Arc::new(Recorder::new());
    recorder.answer(Response::with_json(200, &json!({"data": []})));

    let client = Client::builder("https://api.example.test")
        .token("test-token")
        .transport(recorder.clone())
        .build()
        .unwrap();

    client.send(Request::new(Method::Get, "/api/v1/tags")).await.unwrap();

    let sent = recorder.last().unwrap();
    assert_eq!(sent.url(), "https://api.example.test/api/v1/tags");
    assert_eq!(sent.header("authorization"), Some("Bearer test-token"));
}
```

## In a Laravel Rust application

`laravel/` is a crate of its own, `splicewire-connector-laravel`. It gives the client a transport
that sends through Laravel's HTTP client, which is what lets an application's tests answer the
client's requests with Laravel's HTTP fake, and a service provider that builds the client from the
environment. A client on its own `reqwest` client is one that fake does not see.
`laravel/README.md` says how to use it and what it keeps of the rules above.

## Prove a change

All five must pass:

```bash
cargo build
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo test
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```

On Rust 1.85, the minimum `Cargo.toml` names, four of the five pass and CI runs those four. `cargo clippy` is
held to the pinned toolchain only: the generated `src/api/mod.rs` allows a lint that 1.85's clippy does not know.

The tests use no network. Most send through a `Recorder`. The ones in `tests/runtime/loopback.rs`
send the default transport's bytes to a listener on `127.0.0.1` and read them back. `cargo test`
also compiles every example in this file, and builds `examples/live_proof.rs` without running it.

`cargo test --test conformance` runs the wire replay alone: one test for each domain, each failing
with the cases whose request is not the one the PHP client sent. Add `-- --show-output` to see how
many cases each domain replayed. `cargo test --test harness` tests the replay itself: that it
compares the numbers of two JSON bodies exactly, so `2` and `2.0` are one number and
`9007199254740993` is not `9007199254740992.0`, and that it refuses a file of the corpus that is
not one.

None of these commands builds or tests `laravel/`, which is a workspace of its own. After a change
there, or to the client's builder, its transport or its request and response, run the same five in
`laravel/` on Rust 1.99 or later.

## Prove it against a server

`examples/live_proof.rs` is the one program here that uses a network. It signs in, creates a
thread, reads it back as a typed list and as a single record, deletes it, and checks that a call
without a token and a call for the deleted thread are both refused. Then it creates a composition
and reads an augmentation run for it, which a tenant with no Arranger bound is refused: that 422 is
the one refusal the API declares, and the program checks that it arrives as `Error::Refusal` holding
the declared record:

```bash
SPLICEWIRE_BASE_URL=http://acme.example.localhost:8000 \
SPLICEWIRE_EMAIL=someone@example.test \
SPLICEWIRE_PASSWORD=... \
cargo run --example live_proof
```

`SPLICEWIRE_BASE_URL` is the host of the tenant the account belongs to. The account has to be an
admin of that tenant, and the tenant must have no Arranger bound, which is how a fresh install
starts. Point it at a fresh install or a worktree host, never at a site that holds real data,
because it signs in, it creates and deletes one thread, and it creates one composition that stays:
the client has no method that deletes a composition. It prints one line for each step. It exits
with 1 at the first step that does not hold and with 2 when a variable is missing. It never prints
the token or a response body.

## Requirements

Rust 1.85 or later, the floor `reqwest` 0.13 declares. The direct dependencies are `reqwest`,
`serde` and `serde_json`. `tokio` is declared for the tests only, and so is the `raw_value`
feature of `serde_json`, which the wire replay reads a number's text with. The default transport
needs a Tokio runtime, because `reqwest` does.

`laravel/` is the one part with needs of its own: Rust 1.99 and `laravel-rust` 0.2.0.
