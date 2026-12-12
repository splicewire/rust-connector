//! The client inside a Laravel Rust application: Laravel's HTTP fake answers the client's requests, and the rules the
//! client keeps on its own transport hold on this one.
//!
//! No test reaches a network. A request goes to Laravel's HTTP fake or to a listener on `127.0.0.1`. Every
//! `SPLICEWIRE_*` variable is set here, so nothing from the shell that runs the tests enters one.

use std::collections::BTreeMap;
use std::error::Error as _;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use laravel::config::Env;
use laravel::container::Inject;
use laravel::foundation::{ApplicationBuilder, StartupError};
use laravel::http::client;
use laravel::testing::prelude::*;
use splicewire_connector::api::{compositions, enums, fragments, tags, thread as threads, types};
use splicewire_connector::runtime::{DEFAULT_TIMEOUT, USER_AGENT};
use splicewire_connector::{Client, Error, File, Recorder, Request};
use splicewire_connector_laravel::{LaravelTransport, SplicewireConfig, SplicewireServiceProvider};

const BASE_URL: &str = "https://api.splicewire.test";
const TOKEN: &str = "made-up-token";
const GUEST_TOKEN: &str = "made-up-guest-token";

/// An application with the package and one route of its own that uses the client.
fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("SPLICEWIRE_BASE_URL", BASE_URL),
            ("SPLICEWIRE_TOKEN", TOKEN),
            ("SPLICEWIRE_HTTP_TIMEOUT", "180"),
        ])
        .with_providers(|providers| {
            providers.add(SplicewireServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get(
                    "/tags",
                    async |splicewire: Inject<Client>| -> laravel::Result<String> {
                        let tags = splicewire
                            .tags()
                            .list_tag(tags::ListTagInput::default())
                            .await?;

                        Ok(names(&tags))
                    },
                );
            });
        })
}

fn create() -> Application {
    configure().create()
}

/// The application of a tenant that changes the package's settings in its own configuration.
fn create_for_a_tenant() -> Application {
    configure()
        .with_config(|config, _| {
            let settings = config.section_mut::<SplicewireConfig>();
            settings.base_url = "https://tenant.splicewire.test".to_owned();
            settings.token = None;
        })
        .create()
}

/// The settings of a client that sends to `base_url`.
fn settings(base_url: &str) -> SplicewireConfig {
    SplicewireConfig {
        base_url: base_url.to_owned(),
        token: Some(TOKEN.to_owned()),
        timeout: DEFAULT_TIMEOUT,
    }
}

/// The request the client builds for a call, read from a client that sends nowhere.
async fn built(call: impl AsyncFnOnce(&Client)) -> Request {
    let recorder = Arc::new(Recorder::new());
    let client = Client::builder(BASE_URL)
        .token(TOKEN)
        .transport(recorder.clone())
        .build()
        .expect("a client on a recorder");

    call(&client).await;

    recorder.last().expect("the call built a request")
}

/// The one request the fake saw.
fn only(http: &client::HttpFake) -> client::Request {
    let mut sent = http.sent();
    assert_eq!(sent.len(), 1, "the fake saw {} requests", sent.len());

    sent.remove(0)
}

/// Every header the client put on `expected` is on the request the fake saw.
fn assert_headers(sent: &client::Request, expected: &Request) {
    assert!(!expected.headers().is_empty());
    for (name, value) in expected.headers() {
        assert_eq!(sent.header(name), Some(value.as_str()), "{name}");
    }
}

fn names(tags: &[types::TagData]) -> String {
    tags.iter()
        .map(|tag| tag.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn two_tags() -> serde_json::Value {
    json!({"data": [{"id": "t1", "name": "First"}, {"id": "t2", "name": "Second"}]})
}

fn a_tag_search() -> tags::ListTagInput {
    tags::ListTagInput {
        per_page: Some(50),
        filter: Some(BTreeMap::from([("name".to_owned(), "First".to_owned())])),
        ..tags::ListTagInput::default()
    }
}

fn a_thread() -> threads::CreateThreadInput {
    threads::CreateThreadInput {
        title: Some("A made-up thread".to_owned()),
        ..threads::CreateThreadInput::default()
    }
}

fn an_upload() -> fragments::CreateAttachInput {
    fragments::CreateAttachInput::new(
        File::new("notes.txt", b"made-up notes".to_vec()).with_content_type("text/plain"),
    )
}

/// Everything an error says: its own text, its debug form and the text of every cause under it.
fn everything_said(error: &Error) -> String {
    let mut said = format!("{error}\n{error:?}");
    let mut cause = error.source();
    while let Some(under) = cause {
        said.push_str(&format!("\n{under}\n{under:?}"));
        cause = under.source();
    }

    said
}

/// Laravel's own error under a transport error.
fn laravel_error(error: &Error) -> &client::Error {
    let Error::Transport(cause) = error else {
        panic!("expected a transport error, got {error:?}");
    };

    cause
        .downcast_ref::<client::Error>()
        .expect("the cause is Laravel's HTTP client error")
}

#[laravel::test(app = create)]
async fn the_fake_answers_a_read(app: Application) {
    let http = client::fake()
        .with("api.splicewire.test/beam/taxonomy/tags*", two_tags())
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let tags = splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect("the faked answer");

    assert_eq!(names(&tags), "First, Second");

    let expected = built(async |client| {
        let _ = client.tags().list_tag(a_tag_search()).await;
    })
    .await;
    let sent = only(&http);
    assert_eq!(sent.method().as_str(), "GET");
    assert_eq!(sent.url(), expected.url());
    assert_eq!(
        sent.url(),
        "https://api.splicewire.test/beam/taxonomy/tags?perPage=50&filter%5Bname%5D=First"
    );
    assert_eq!(sent.header("authorization"), Some("Bearer made-up-token"));
    assert_eq!(sent.header("accept"), Some("application/json"));
    assert_headers(&sent, &expected);
    assert!(sent.body().is_empty());
}

#[laravel::test(app = create)]
async fn the_fake_sees_a_write(app: Application) {
    let http = client::fake()
        .with(
            "api.splicewire.test/splice/tower/threads",
            client::response()
                .status(201)
                .json(json!({"data": {"id": "th1", "title": "A made-up thread"}})),
        )
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let thread = splicewire
        .thread()
        .create_thread(a_thread())
        .await
        .expect("the faked answer");

    assert_eq!(thread.id, "th1");

    let expected = built(async |client| {
        let _ = client.thread().create_thread(a_thread()).await;
    })
    .await;
    let sent = only(&http);
    assert_eq!(sent.method().as_str(), "POST");
    assert_eq!(
        sent.url(),
        "https://api.splicewire.test/splice/tower/threads"
    );
    assert_eq!(sent.header("content-type"), Some("application/json"));
    assert_headers(&sent, &expected);
    assert!(!sent.body().is_empty());
    assert_eq!(sent.body(), expected.body_bytes());
    assert_eq!(sent.data()["title"], "A made-up thread");
}

#[laravel::test(app = create)]
async fn the_fake_sees_an_upload(app: Application) {
    let http = client::fake()
        .with(
            "api.splicewire.test/splice/tower/fragments/attach",
            json!({"data": {"id": "f1"}}),
        )
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let answer = splicewire
        .fragments()
        .attach(an_upload())
        .await
        .expect("the faked answer");

    assert_eq!(answer.status, 200);
    assert_eq!(answer.value().expect("a JSON answer")["data"]["id"], "f1");

    let expected = built(async |client| {
        let _ = client.fragments().attach(an_upload()).await;
    })
    .await;
    let sent = only(&http);
    assert_eq!(sent.method().as_str(), "POST");
    assert_headers(&sent, &expected);
    assert!(
        sent.header("content-type")
            .is_some_and(|value| value.starts_with("multipart/form-data; boundary="))
    );
    // The client hands Laravel a body it has already encoded, so the fake holds the upload as bytes.
    assert_eq!(sent.body(), expected.body_bytes());
    let body = String::from_utf8_lossy(sent.body());
    for part in [
        "name=\"file\"; filename=\"notes.txt\"",
        "Content-Type: text/plain",
        "made-up notes",
    ] {
        assert!(body.contains(part), "{part}\n{body}");
    }
}

#[laravel::test(app = create)]
async fn a_faked_refusal_is_the_typed_refusal(app: Application) {
    let http = client::fake()
        .with(
            "api.splicewire.test/splice/tower/compositions/c1/augmentation*",
            client::response().status(422).json(json!({
                "code": "binding_absent",
                "detail": "No Arranger is bound for this tenant.",
                "stage": null,
                "attempts": null,
                "refusal_reason": null,
                "members": [],
            })),
        )
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let error = splicewire
        .compositions()
        .augmentation("c1", compositions::AugmentationCompositionInput::default())
        .await
        .expect_err("a refusal");

    assert!(matches!(error, Error::Refusal(_)), "{error:?}");
    assert_eq!(error.status(), Some(422));
    let refusal = error
        .refusal::<types::AugmentationErrorData833de8e7>()
        .expect("the declared refusal");
    assert_eq!(
        refusal.code,
        enums::AugmentationErrorCode3be7cd69::BindingAbsent
    );
    assert_eq!(refusal.detail, "No Arranger is bound for this tenant.");
    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn a_faked_failed_connection_is_a_transport_error(app: Application) {
    let http = client::fake()
        .with("api.splicewire.test/*", client::failed_connection())
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let error = splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect_err("a failed connection");

    assert!(
        matches!(laravel_error(&error), client::Error::Connection(_)),
        "{error:?}"
    );
    // The fake's failure holds no `reqwest` error, so the client says that the request did not complete and no more.
    assert_eq!(error.to_string(), "the request did not complete");
    assert_eq!(format!("{error:?}"), "Transport(..)");
    assert_eq!(error.status(), None);
    assert!(!everything_said(&error).contains(TOKEN));
    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn a_stray_request_is_refused_and_not_sent(app: Application) {
    let http = client::fake()
        .with("another-host.test/*", 200)
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let error = splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect_err("a stray request");

    let client::Error::Invalid(invalid) = laravel_error(&error) else {
        panic!("expected a refused request, got {error:?}");
    };
    assert!(invalid.is_stray());
    assert!(!everything_said(&error).contains(TOKEN));
    assert!(http.recorded().is_empty());
}

#[laravel::test(app = create)]
async fn a_faked_redirect_is_the_answer(app: Application) {
    let http = client::fake()
        .with(
            "api.splicewire.test/*",
            client::response()
                .status(302)
                .header("location", "https://another-host.test/elsewhere"),
        )
        .with("another-host.test/*", two_tags())
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let error = splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect_err("a redirect");

    assert!(matches!(error, Error::Api(_)), "{error:?}");
    assert_eq!(error.status(), Some(302));
    assert_eq!(
        error
            .response()
            .and_then(|response| response.header("location")),
        Some("https://another-host.test/elsewhere")
    );
    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn a_redirect_from_a_server_is_not_followed() {
    let server = listen(|base_url| {
        vec![
            Reply::Answer(answer(
                "302 Found",
                &format!("Location: {base_url}/elsewhere\r\n"),
                "",
            )),
            Reply::Answer(answer("200 OK", "", &two_tags().to_string())),
        ]
    });
    let splicewire =
        splicewire_connector_laravel::client(&settings(&server.base_url)).expect("a client");

    let error = splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect_err("a redirect");

    assert!(matches!(error, Error::Api(_)), "{error:?}");
    assert_eq!(error.status(), Some(302));
    assert_eq!(
        error
            .response()
            .and_then(|response| response.header("location")),
        Some(format!("{}/elsewhere", server.base_url).as_str())
    );
    assert_eq!(server.requests().len(), 1);
}

/// Contract section 7, "A call is sent once". Laravel's HTTP client sends a request again when a request asks it to:
/// after a failed connection or a status outside 200 to 299, waiting as long as a `Retry-After` says. The transport
/// never asks, so each of these calls is one request, and what came of it is what the caller gets.
#[laravel::test(app = create)]
async fn each_call_sends_one_request(app: Application) {
    let http = client::fake()
        .with(
            "api.splicewire.test/beam/taxonomy/tags*",
            client::response()
                .status(503)
                .header("retry-after", "0")
                .body("down for a moment"),
        )
        .with(
            "api.splicewire.test/splice/tower/threads",
            client::response().status(429).header("retry-after", "0"),
        )
        .with(
            "api.splicewire.test/splice/tower/compositions/c1/augmentation*",
            client::failed_connection(),
        )
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let read = splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect_err("a server error");
    let write = splicewire
        .thread()
        .create_thread(a_thread())
        .await
        .expect_err("a 429");
    let lost = splicewire
        .compositions()
        .augmentation("c1", compositions::AugmentationCompositionInput::default())
        .await
        .expect_err("a failed connection");

    assert!(matches!(read, Error::Api(_)), "{read:?}");
    assert_eq!(read.status(), Some(503));
    assert_eq!(
        read.response().map(|response| response.text().into_owned()),
        Some("down for a moment".to_owned())
    );
    assert_eq!(write.status(), Some(429));
    assert_eq!(lost.status(), None);
    let sent: Vec<String> = http
        .sent()
        .iter()
        .map(|request| request.method().as_str().to_owned())
        .collect();
    assert_eq!(sent, ["GET", "POST", "GET"]);
}

#[laravel::test(app = create)]
async fn a_route_of_the_application_gets_the_client(app: Application) {
    let http = client::fake()
        .with("api.splicewire.test/beam/taxonomy/tags*", two_tags())
        .prevent_stray_requests();

    app.get("/tags")
        .await
        .assert_ok()
        .assert_see("First, Second");

    assert_eq!(
        only(&http).url(),
        "https://api.splicewire.test/beam/taxonomy/tags"
    );
}

#[laravel::test(app = create_for_a_tenant)]
async fn an_application_changes_the_settings(app: Application) {
    let http = client::fake()
        .with("tenant.splicewire.test/beam/taxonomy/tags*", two_tags())
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    let tags = splicewire
        .tags()
        .list_tag(tags::ListTagInput::default())
        .await
        .expect("the faked answer");

    assert_eq!(names(&tags), "First, Second");
    let sent = only(&http);
    assert_eq!(
        sent.url(),
        "https://tenant.splicewire.test/beam/taxonomy/tags"
    );
    assert_eq!(sent.header("authorization"), None);
    assert_eq!(
        app.config().section::<SplicewireConfig>().timeout,
        DEFAULT_TIMEOUT
    );
}

#[laravel::test(app = create)]
async fn a_guest_client_built_by_hand_goes_through_the_fake() {
    let http = client::fake()
        .with("acme.splicewire.test/beam/taxonomy/tags*", two_tags())
        .prevent_stray_requests();
    let guest = Client::builder("https://acme.splicewire.test")
        .guest_token(GUEST_TOKEN)
        .transport(LaravelTransport::default())
        .build()
        .expect("a guest client");

    let tags = guest
        .tags()
        .list_tag(tags::ListTagInput::default())
        .await
        .expect("the faked answer");

    assert_eq!(names(&tags), "First, Second");
    let sent = only(&http);
    assert_eq!(
        sent.url(),
        "https://acme.splicewire.test/beam/taxonomy/tags"
    );
    assert_eq!(sent.header("x-guest-token"), Some(GUEST_TOKEN));
    assert_eq!(sent.header("authorization"), None);
}

/// The control: without this crate's transport the client sends on its own, and Laravel's fake neither sees the
/// request nor stops it.
#[laravel::test(app = create)]
async fn the_client_on_its_own_transport_is_not_faked() {
    let http = client::fake().prevent_stray_requests();
    let server = listen(|_| {
        vec![Reply::Answer(answer(
            "200 OK",
            "",
            &json!({"data": [{"id": "t1", "name": "From the listener"}]}).to_string(),
        ))]
    });
    let on_its_own = Client::builder(&server.base_url)
        .token(TOKEN)
        .build()
        .expect("a client on its own transport");

    let tags = on_its_own
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect("the listener's answer");

    assert_eq!(names(&tags), "From the listener");
    assert_eq!(server.requests().len(), 1);
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn a_request_really_sent_is_the_request_the_client_builds() {
    let server = listen(|_| {
        vec![Reply::Answer(answer(
            "201 Created",
            "",
            &json!({"data": {"id": "th1", "title": "A made-up thread"}}).to_string(),
        ))]
    });
    let splicewire =
        splicewire_connector_laravel::client(&settings(&server.base_url)).expect("a client");

    let thread = splicewire
        .thread()
        .create_thread(a_thread())
        .await
        .expect("the listener's answer");

    assert_eq!(thread.id, "th1");

    let expected = built(async |client| {
        let _ = client.thread().create_thread(a_thread()).await;
    })
    .await;
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let (head, body) = head_and_body(&requests[0]);
    assert!(
        head.starts_with("post /splice/tower/threads http/1.1\r\n"),
        "{head}"
    );
    for line in [
        "\r\nauthorization: bearer made-up-token\r\n",
        "\r\naccept: application/json\r\n",
        "\r\ncontent-type: application/json\r\n",
    ] {
        assert!(head.contains(line), "{line}\n{head}");
    }
    let named: Vec<&str> = head
        .lines()
        .filter(|line| line.starts_with("user-agent:"))
        .collect();
    assert_eq!(
        named,
        vec![format!("user-agent: {USER_AGENT}").as_str()],
        "{head}"
    );
    assert_eq!(body, expected.body_bytes());
}

/// Laravel's HTTP client names itself on a request that names no one. The client's request names the client, so
/// that is the one name the fake, and the API, see.
#[laravel::test(app = create)]
async fn a_request_through_the_fake_carries_the_clients_name(app: Application) {
    let http = client::fake()
        .with("api.splicewire.test/beam/taxonomy/tags*", two_tags())
        .prevent_stray_requests();
    let splicewire = app.resolve::<Client>().await;

    splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect("the faked answer");

    let sent = only(&http);
    let named: Vec<&str> = sent
        .headers()
        .get_all("user-agent")
        .iter()
        .map(|value| value.to_str().expect("a name that is text"))
        .collect();
    assert_eq!(named, vec![USER_AGENT]);
}

#[laravel::test(app = create)]
async fn a_request_that_outlives_its_limit_fails() {
    let (release, held) = mpsc::channel();
    let server = listen(|_| {
        vec![Reply::Late(
            held,
            answer("200 OK", "", &two_tags().to_string()),
        )]
    });
    let splicewire = splicewire_connector_laravel::client(&SplicewireConfig {
        timeout: Duration::from_millis(50),
        ..settings(&server.base_url)
    })
    .expect("a client");

    let outcome = splicewire.tags().list_tag(a_tag_search()).await;
    drop(release);

    let error = outcome.expect_err("the limit passed");
    assert!(laravel_error(&error).is_timeout(), "{error:?}");
    // Laravel keeps this limit with a timer of its own, so no `reqwest` error says that the time ran out, and the
    // client says only that the request did not complete. Laravel's error, the cause, says why and where.
    assert_eq!(error.to_string(), "the request did not complete");
    assert_eq!(format!("{error:?}"), "Transport(..)");
    assert!(everything_said(&error).contains(&server.base_url));
    assert!(!format!("{error} {error:?}").contains(&server.base_url));
}

#[laravel::test(app = create)]
async fn a_connection_that_is_not_made_is_read_from_under_laravels_error() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port is free");
    let address = listener.local_addr().expect("the listener has an address");
    drop(listener);

    let splicewire = splicewire_connector_laravel::client(&settings(&format!("http://{address}")))
        .expect("a client");

    let error = splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect_err("nothing listens there");

    // Laravel's error holds `reqwest`'s as its cause, and the client reads from that what went wrong. It repeats
    // neither error's words, which name the address the request went to.
    assert!(
        matches!(laravel_error(&error), client::Error::Connection(_)),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "the request did not complete: the connection was not made"
    );
    assert_eq!(format!("{error:?}"), "Transport(NotConnected)");
    assert!(everything_said(&error).contains(&address.to_string()));
    assert!(!format!("{error} {error:?}").contains(&address.to_string()));
    assert!(!everything_said(&error).contains(TOKEN));
    assert_eq!(error.status(), None);
    assert!(!everything_said(&error).contains(TOKEN));
}

#[laravel::test]
async fn outside_an_application_the_transport_answers_with_an_error() {
    let splicewire = Client::builder(BASE_URL)
        .token(TOKEN)
        .transport(LaravelTransport::default())
        .build()
        .expect("a client");

    let error = splicewire
        .tags()
        .list_tag(a_tag_search())
        .await
        .expect_err("no application");

    assert!(matches!(error, Error::Transport(_)), "{error:?}");
    // Why is the cause's to say: the error's own text is the same for every request that did not complete.
    assert_eq!(error.to_string(), "the request did not complete");
    assert!(
        everything_said(&error).contains("inside the application"),
        "{}",
        everything_said(&error)
    );
    assert!(!everything_said(&error).contains(TOKEN));
}

#[test]
fn the_settings_come_from_the_environment() {
    let least = SplicewireConfig::from_env(&Env::from_iter([("SPLICEWIRE_BASE_URL", BASE_URL)]));

    assert_eq!(least.base_url, BASE_URL);
    assert_eq!(least.token, None);
    assert_eq!(least.timeout, Duration::from_secs(180));
    assert_eq!(least.timeout, DEFAULT_TIMEOUT);

    let all = SplicewireConfig::from_env(&Env::from_iter([
        ("SPLICEWIRE_BASE_URL", "https://tenant.splicewire.test"),
        ("SPLICEWIRE_TOKEN", TOKEN),
        ("SPLICEWIRE_HTTP_TIMEOUT", "45"),
    ]));

    assert_eq!(all.base_url, "https://tenant.splicewire.test");
    assert_eq!(all.token.as_deref(), Some(TOKEN));
    assert_eq!(all.timeout, Duration::from_secs(45));
}

#[test]
fn the_settings_never_print_the_token() {
    let printed = format!("{:?}", settings(BASE_URL));

    assert!(printed.contains(BASE_URL), "{printed}");
    assert!(!printed.contains(TOKEN), "{printed}");
}

#[test]
fn the_application_does_not_start_without_a_base_url() {
    let error = Application::configure()
        .replace_env(Env::default())
        .with_providers(|providers| {
            providers.add(SplicewireServiceProvider);
        })
        .try_create()
        .expect_err("no base URL");

    let StartupError::Env(error) = error else {
        panic!("expected a missing variable, got {error:?}");
    };
    assert!(
        error
            .to_string()
            .contains("`SPLICEWIRE_BASE_URL` is required, but isn't set"),
        "{error}"
    );
}

#[laravel::test]
async fn the_application_does_not_boot_with_a_limit_of_nothing() {
    let app = Application::configure()
        .replace_env(Env::from_iter([
            ("SPLICEWIRE_BASE_URL", BASE_URL),
            ("SPLICEWIRE_HTTP_TIMEOUT", "0"),
        ]))
        .with_providers(|providers| {
            providers.add(SplicewireServiceProvider);
        })
        .create();

    let error = app.boot().await.expect_err("a limit of nothing");

    assert!(
        format!("{error:?}").contains("the timeout has to be longer than nothing"),
        "{error:?}"
    );
}

/// What a listener does with a connection once it has read the request.
enum Reply {
    /// Write this answer.
    Answer(String),
    /// Hold the connection until the test lets go of it, or for three seconds, and then write this answer. A request
    /// with a short limit fails first; one that kept a longer limit gets the answer.
    Late(Receiver<()>, String),
}

/// A listener on `127.0.0.1` and the requests it has read, as bytes.
struct Server {
    base_url: String,
    read: Receiver<Vec<u8>>,
}

impl Server {
    /// The requests read so far. A request is here before its answer is written.
    fn requests(&self) -> Vec<Vec<u8>> {
        self.read.try_iter().collect()
    }
}

/// A listener that gives its connections these replies in order, one request to a connection. It is told its own base
/// URL, for a reply that points back at it.
fn listen(replies: impl FnOnce(&str) -> Vec<Reply>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port on the loopback interface");
    let base_url = format!(
        "http://{}",
        listener.local_addr().expect("the listener's address")
    );
    let replies = replies(&base_url);
    let (seen, read) = mpsc::channel();

    thread::spawn(move || serve(&listener, replies, &seen));

    Server { base_url, read }
}

fn serve(listener: &TcpListener, replies: Vec<Reply>, seen: &Sender<Vec<u8>>) {
    for reply in replies {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let request = read_request(&mut stream);
        if seen.send(request).is_err() {
            return;
        }

        let answer = match reply {
            Reply::Answer(answer) => answer,
            Reply::Late(held, answer) => {
                let _ = held.recv_timeout(Duration::from_secs(3));
                answer
            }
        };
        let _ = stream.write_all(answer.as_bytes());
    }
}

/// One whole request: its head, and as many bytes of body as its `Content-Length` says.
fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if request.len() >= end + 4 + length {
                return request;
            }
        }

        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return request,
            Ok(count) => request.extend_from_slice(&chunk[..count]),
        }
    }
}

/// A request's head in lower case, and its body.
fn head_and_body(request: &[u8]) -> (String, &[u8]) {
    let end = request
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("a whole request head");

    (
        format!(
            "{}\r\n",
            String::from_utf8_lossy(&request[..end]).to_ascii_lowercase()
        ),
        &request[end + 4..],
    )
}

/// An answer on the wire, closing the connection after it.
fn answer(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}
