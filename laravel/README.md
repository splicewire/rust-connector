# splicewire/rust-connector: the Laravel Rust package

The Splicewire API client inside a [Laravel Rust](https://laravel.com/rust) application. The crate
is `splicewire-connector-laravel`; in code it is `splicewire_connector_laravel`.

The client, `splicewire-connector`, sends through a `reqwest` client of its own, and Laravel's HTTP
fake answers only requests sent through Laravel's HTTP client. This crate gives the client a
transport that sends through Laravel's HTTP client, so a test of the application answers
Splicewire's API with `laravel::http::client::fake()` and reaches no network. It also gives the
application a service provider that builds the client from the environment.

It is a crate of its own so that the client's crate depends on nothing of Laravel's.

## Install

```sh
cargo add splicewire-connector splicewire-connector-laravel
```

This crate's version is its own, not the client's. Its release tag is
`splicewire-connector-laravel-vX.Y.Z`.

## Use

Add the provider to the application, and take the client in a handler:

```rust,no_run
use laravel::Application;
use laravel::container::Inject;
use splicewire_connector::Client;
use splicewire_connector::api::tags::ListTagInput;
use splicewire_connector_laravel::SplicewireServiceProvider;

let app = Application::configure()
    .with_providers(|providers| {
        providers.add(SplicewireServiceProvider);
    })
    .with_routing(|routing, _| {
        routing.web(|route| {
            route.get("/tags", async |splicewire: Inject<Client>| -> laravel::Result<String> {
                let tags = splicewire.tags().list_tag(ListTagInput::default()).await?;

                Ok(tags.into_iter().map(|tag| tag.name).collect::<Vec<_>>().join(", "))
            });
        });
    })
    .create();
# let _ = app;
```

The provider reads three variables from the application's environment. The names are the ones
`splicewire/laravel-connector` reads:

| Variable | What it sets |
|---|---|
| `SPLICEWIRE_BASE_URL` | The base URL of the API. The application does not start without one. |
| `SPLICEWIRE_TOKEN` | The bearer token. Without one the client sends no token. |
| `SPLICEWIRE_HTTP_TIMEOUT` | How long a whole request may take, in seconds. 180 unless set. |

They are the section `SplicewireConfig` of the application's configuration, which `with_config`
changes with `config.section_mut::<SplicewireConfig>()`. A setting the client refuses, a limit of
nothing for one, stops the application when it boots. Printing the section never shows the token.

A client built by hand sends the same way. A guest client, for one:

```rust,no_run
use splicewire_connector::Client;
use splicewire_connector_laravel::LaravelTransport;

# fn example() -> Result<(), splicewire_connector::Error> {
let guest = Client::builder("https://acme.example.test")
    .guest_token("a-guest-token")
    .transport(LaravelTransport::default())
    .build()?;
# let _ = guest;
# Ok(()) }
```

## Test your application without a network

Inside a test of the application, `#[laravel::test(app = create)]` for one:

```rust,no_run
use laravel::http::client;
use laravel::testing::prelude::*;
use splicewire_connector::Client;
use splicewire_connector::api::tags::ListTagInput;

async fn lists_tags(app: Application) {
    let http = client::fake()
        .with(
            "api.example.test/beam/taxonomy/tags*",
            json!({"data": [{"id": "t1", "name": "First"}]}),
        )
        .prevent_stray_requests();

    let splicewire = app.resolve::<Client>().await;
    let tags = splicewire.tags().list_tag(ListTagInput::default()).await.unwrap();
    assert_eq!(tags[0].name, "First");

    let sent = http.sent();
    assert_eq!(sent[0].url(), "https://api.example.test/beam/taxonomy/tags");
    assert_eq!(sent[0].header("authorization"), Some("Bearer test-token"));
}
```

A faked status outside 200 to 299 reaches the client as that response, so a refusal the API
declares is still `Error::Refusal`. A faked failed connection, and a request the fake refuses
because nothing answers it, are `Error::Transport` with Laravel's error as the cause:
`cause.downcast_ref::<laravel::http::client::Error>()` reads it.

The transport error's own text never repeats Laravel's, which names the URL. It reads
`the request did not complete`, with `: the connection was not made` after it when the `reqwest`
error under Laravel's says so. A request that outlives its limit gets the first words and no more,
because Laravel keeps that limit with a timer of its own: `is_timeout()` on Laravel's error tells
you.

The fake holds a request's body as the bytes the client sent. For an upload that is the whole
multipart body, read with `body()`: `files()` lists only what Laravel's own `attach` added, so it
is empty.

## What the transport keeps

`LaravelTransport` keeps three rules of the client where Laravel's HTTP client would do otherwise:

- **No redirect is followed.** A 3xx comes back as `Error::Api` with its `Location` header
  readable.
- **Each call sends one request.** The transport never asks Laravel to try again.
- **The limit is the client's**, 180 seconds unless `SPLICEWIRE_HTTP_TIMEOUT` says otherwise, in
  place of the 30 seconds Laravel gives a request. `LaravelTransport::new(limit)` sets another for
  a client built by hand.

The transport holds an HTTP client of its own to keep them. The application's fakes answer it.
The hooks and settings of the application's default HTTP client do not apply to it. Its requests
carry the client's own `User-Agent`, `splicewire-rust-connector/<version>`, in place of Laravel's
(`Laravel-Rust/<version>`).

Laravel's HTTP client works inside the application: while it handles a request or runs a command,
in `Application::scope`, or in a task spawned with `laravel::task::spawn`. Anywhere else, a task
spawned with `tokio::spawn` among them, a call through the transport returns `Error::Transport`
and sends nothing.

## Prove a change

All five must pass, on Rust 1.99 or later, from this directory:

```bash
cargo build
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo test
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```

The tests use no network. A request goes to Laravel's fake or to a listener on `127.0.0.1`, and
the host names and tokens in them are made up. `cargo test` also compiles every example in this
file. The commands of the client's crate do not build or test this one, which is a workspace of
its own.

## Requirements

Rust 1.99 or later, Laravel Rust's floor, and `laravel-rust` 0.2.0 exactly, the version
`Cargo.toml` names. Laravel Rust is a beta that says its API may change before 1.0, so another
version is proved by running the tests here against it.

`Cargo.toml` names the client by version and by path. A build in this repository uses the
directory above; the published crate uses that version from crates.io.
