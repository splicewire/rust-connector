# splicewire/rust-connector

The Rust API client for Splicewire. The crate is `splicewire-connector`; in code it is
`splicewire_connector`.

The crate has two halves:

- `src/runtime/` is written by hand: the client, its transport, the request and the response.
- `src/api/` is generated from the platform's OpenAPI spec, by the same build that generates
  `splicewire/laravel-connector`. It holds one module per domain, with its types, enums and
  refusals.

The generated half is not in this repository yet. Until it lands, a caller builds each request by
hand, as below.

Both halves follow one set of rules, the client contract in `splicewire/laravel-beam`:
`docs/go-and-rust-client-contract.md`. The Go client, `splicewire/go-connector`, follows the same
contract.

## Use

```rust
use splicewire_connector::{Client, Error, Method, Request};

async fn tags(token: &str) -> Result<(), Error> {
    let client = Client::builder("https://api.example.test").token(token).build()?;

    let mut request = Request::new(Method::Get, "/api/v1/tags");
    request.query("page", &2_i64);

    let response = client.send(request).await?;
    println!("{} {}", response.status, response.text());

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
- **Timeouts.** A request may take 180 seconds, with 10 seconds to connect. Change the first with
  `.timeout(duration)`. Dropping the future cancels the request.
- **Your own HTTP client.** `.reqwest(client)` sends through a `reqwest::Client` you built.
  `.transport(transport)` replaces the transport altogether; a custom transport owns its timeouts.
- **TLS** is verified by the client this crate builds, and no setting turns that off. A client you
  pass with `.reqwest` keeps its own settings.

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

## Prove a change

All four must pass:

```bash
cargo build
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo test
```

The tests use no network. Most send through a `Recorder`. The ones in `tests/runtime/loopback.rs`
send the default transport's bytes to a listener on `127.0.0.1` and read them back. `cargo test`
also compiles every example in this file.

## Requirements

Rust 1.85 or later, the floor `reqwest` 0.13 declares. The direct dependencies are `reqwest`,
`serde` and `serde_json`; `tokio` is declared for the tests only. The default transport needs a
Tokio runtime, because `reqwest` does.
