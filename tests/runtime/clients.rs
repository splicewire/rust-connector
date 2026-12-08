//! Contract section 7: how a client is built, which token it sends, and what it refuses.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use splicewire_connector::runtime::{DEFAULT_CONNECT_TIMEOUT, DEFAULT_TIMEOUT, USER_AGENT};
use splicewire_connector::{Client, Error, Method, Recorder, Request, Response};

use super::{BASE_URL, recorded};

fn config_message(result: Result<Client, Error>) -> String {
    match result {
        Err(Error::Config(message)) => message,
        Err(other) => panic!("expected a configuration error, got {other:?}"),
        Ok(_) => panic!("expected a configuration error, got a client"),
    }
}

#[tokio::test]
async fn a_bearer_client_sends_its_token_and_accepts_json() {
    let (client, recorder) = recorded();

    client
        .send(Request::new(Method::Get, "/api/v1/tags"))
        .await
        .unwrap();

    let request = recorder.last().unwrap();
    assert_eq!(request.header("accept"), Some("application/json"));
    assert_eq!(request.header("authorization"), Some("Bearer secret-token"));
    assert_eq!(request.header("x-guest-token"), None);
}

#[tokio::test]
async fn a_client_with_no_token_sends_no_token() {
    let recorder = Arc::new(Recorder::new());
    let client = Client::builder(BASE_URL)
        .transport(recorder.clone())
        .build()
        .unwrap();

    client
        .send(Request::new(Method::Get, "/api/v1/tags"))
        .await
        .unwrap();

    let request = recorder.last().unwrap();
    assert_eq!(request.header("accept"), Some("application/json"));
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("x-guest-token"), None);
}

#[tokio::test]
async fn a_guest_client_sends_the_guest_token_and_never_a_bearer() {
    let recorder = Arc::new(Recorder::new());
    let client = Client::builder("https://acme.example.test")
        .guest_token("guest-123")
        .transport(recorder.clone())
        .build()
        .unwrap();

    client
        .send(Request::new(Method::Get, "/api/v1/intake"))
        .await
        .unwrap();

    let request = recorder.last().unwrap();
    assert_eq!(request.header("x-guest-token"), Some("guest-123"));
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.url(), "https://acme.example.test/api/v1/intake");
}

#[test]
fn the_guest_constructor_builds_a_client_for_the_tenant_host() {
    let client = Client::guest("https://acme.example.test/", "guest-123").unwrap();

    assert_eq!(client.base_url(), "https://acme.example.test");
}

#[test]
fn a_guest_client_refuses_an_empty_token() {
    for blank in ["", "   ", "\t"] {
        let message = config_message(Client::guest("https://acme.example.test", blank));

        assert!(message.contains("guest token is empty"), "{message}");
    }
}

#[test]
fn a_guest_client_refuses_a_bearer_token() {
    let message = config_message(
        Client::builder("https://acme.example.test")
            .token("secret")
            .guest_token("guest-123")
            .build(),
    );

    assert!(
        message.contains("never carries a bearer token"),
        "{message}"
    );
}

#[test]
fn an_empty_bearer_token_is_refused_rather_than_sent() {
    let message = config_message(Client::builder(BASE_URL).token(" ").build());

    assert!(message.contains("bearer token is empty"), "{message}");
}

#[test]
fn a_token_that_would_break_the_header_is_refused() {
    let message = config_message(Client::builder(BASE_URL).token("abc\r\nx-evil: 1").build());

    assert!(message.contains("control character"), "{message}");
}

#[test]
fn the_base_url_loses_its_trailing_slash() {
    for given in [
        "https://api.example.test",
        "https://api.example.test/",
        "https://api.example.test//",
    ] {
        assert_eq!(
            Client::builder(given).build().unwrap().base_url(),
            "https://api.example.test"
        );
    }

    let nested = Client::builder("http://localhost:8080/tenant/")
        .build()
        .unwrap();
    assert_eq!(nested.base_url(), "http://localhost:8080/tenant");
}

#[test]
fn a_base_url_that_is_not_an_http_url_is_refused() {
    for given in [
        "",
        "api.example.test",
        "/api",
        "ftp://api.example.test",
        "mailto:a@example.test",
    ] {
        let message = config_message(Client::builder(given).build());

        assert!(message.contains("base URL"), "{given:?}: {message}");
    }
}

#[test]
fn a_base_url_that_is_refused_is_not_repeated() {
    for given in [
        "https://api.example.test?api_key=hunter2-in-the-query",
        "ftp://hunter2-in-the-host.example.test",
        "https://user:hunter2-in-the-password@api.example.test",
        "https://user:hunter2-in-a-url-that-does-not-parse@api.example.test:port",
    ] {
        let message = config_message(Client::builder(given).build());

        assert!(message.contains("base URL"), "{message}");
        assert!(!message.contains("hunter2"), "{message}");
    }
}

/// Each of these is refused by the URL parser itself, for a different reason of its own: a port that is not a
/// number, an address in brackets that is not IPv6, a host that is no domain name, no host, a host that ends in a
/// number and is not IPv4, no scheme, and a host no scheme allows. The error says the same of all of them.
#[test]
fn a_base_url_that_does_not_parse_is_told_in_the_runtimes_words() {
    for given in [
        "https://api.example.test:made-up-secret",
        "https://[made-up-secret]",
        "https://made-up secret.example.test",
        "https://user:made-up-secret@",
        "https://made-up-secret.example.test.1.2.3.4.5",
        "made-up-secret",
        "//made-up-secret.example.test",
        "other://made-up secret",
    ] {
        let error = Client::builder(given)
            .build()
            .expect_err("the URL parser refuses it");

        assert_eq!(
            error.to_string(),
            "the client is set up wrongly: the base URL is not a URL",
            "{given:?}"
        );
        assert_eq!(
            format!("{error:?}"),
            r#"Config("the base URL is not a URL")"#,
            "{given:?}"
        );
    }
}

#[test]
fn a_base_url_with_a_query_or_a_fragment_is_refused() {
    for given in [
        "https://api.example.test?x=1",
        "https://api.example.test/#top",
    ] {
        let message = config_message(Client::builder(given).build());

        assert!(
            message.contains("query string or a fragment"),
            "{given:?}: {message}"
        );
    }
}

#[test]
fn a_base_url_with_a_user_name_or_a_password_is_refused() {
    for given in [
        "https://user@api.example.test",
        "https://user:secret@api.example.test",
        "https://:secret@api.example.test",
    ] {
        let message = config_message(Client::builder(given).build());

        assert!(
            message.contains("user name or a password"),
            "{given:?}: {message}"
        );
        assert!(!message.contains("secret"), "{message}");
    }
}

#[test]
fn the_default_timeouts_are_the_php_clients() {
    assert_eq!(DEFAULT_TIMEOUT, Duration::from_secs(180));
    assert_eq!(DEFAULT_CONNECT_TIMEOUT, Duration::from_secs(10));
}

#[test]
fn a_custom_transport_owns_its_timeouts() {
    let message = config_message(
        Client::builder(BASE_URL)
            .transport(Recorder::new())
            .timeout(Duration::from_secs(5))
            .build(),
    );

    assert!(message.contains("owns its timeouts"), "{message}");
}

#[test]
fn a_timeout_of_nothing_is_refused() {
    let message = config_message(Client::builder(BASE_URL).timeout(Duration::ZERO).build());
    assert!(message.contains("longer than nothing"), "{message}");

    let message = config_message(
        Client::builder(BASE_URL)
            .reqwest(reqwest::Client::new())
            .timeout(Duration::ZERO)
            .build(),
    );
    assert!(message.contains("longer than nothing"), "{message}");
}

#[test]
fn a_transport_and_a_reqwest_client_cannot_both_be_set() {
    let message = config_message(
        Client::builder(BASE_URL)
            .transport(Recorder::new())
            .reqwest(reqwest::Client::new())
            .build(),
    );

    assert!(message.contains("not both"), "{message}");
}

#[test]
fn the_default_client_builds_with_and_without_a_timeout() {
    assert!(Client::builder(BASE_URL).token("secret").build().is_ok());
    assert!(
        Client::builder(BASE_URL)
            .timeout(Duration::from_secs(5))
            .build()
            .is_ok()
    );
    assert!(
        Client::builder(BASE_URL)
            .reqwest(reqwest::Client::new())
            .timeout(Duration::from_secs(5))
            .build()
            .is_ok()
    );
}

#[test]
fn a_client_does_not_print_its_token() {
    let client = Client::builder(BASE_URL)
        .token("secret-token")
        .build()
        .unwrap();
    let printed = format!("{client:?}");

    assert!(!printed.contains("secret-token"), "{printed}");
    assert!(printed.contains("api.example.test"), "{printed}");
}

#[test]
fn a_client_and_its_calls_can_cross_threads() {
    fn crosses_threads<T: Send>(_: &T) {}
    fn is_shared<T: Send + Sync + Clone + 'static>() {}
    fn is_an_error<T: std::error::Error + Send + Sync + 'static>() {}

    is_shared::<Client>();
    is_an_error::<Error>();

    let (client, _) = recorded();
    let call = client.send(Request::new(Method::Get, "/api/v1/tags"));

    crosses_threads(&call);
}

#[tokio::test]
async fn clones_share_one_transport() {
    let (client, recorder) = recorded();
    let clone = client.clone();

    client
        .send(Request::new(Method::Get, "/api/v1/a"))
        .await
        .unwrap();
    clone
        .send(Request::new(Method::Get, "/api/v1/b"))
        .await
        .unwrap();

    let paths: Vec<String> = recorder
        .requests()
        .iter()
        .map(|r| r.path().to_owned())
        .collect();
    assert_eq!(paths, ["/api/v1/a", "/api/v1/b"]);
}

/// The `User-Agent` values a request carries, whatever the case of the header's name.
fn user_agents(request: &Request) -> Vec<&str> {
    request
        .headers()
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("user-agent"))
        .map(|(_, value)| value.as_str())
        .collect()
}

#[tokio::test]
async fn a_client_names_itself_in_user_agent() {
    let name = format!("splicewire-rust-connector/{}", env!("CARGO_PKG_VERSION"));
    assert_eq!(USER_AGENT, name);
    let version: Vec<&str> = env!("CARGO_PKG_VERSION").split('.').collect();
    assert_eq!(version.len(), 3, "{version:?}");
    assert!(
        version
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())),
        "{version:?}"
    );

    let (bearer, bearer_recorder) = recorded();
    let guest_recorder = Arc::new(Recorder::new());
    let guest = Client::builder("https://acme.example.test")
        .guest_token("guest-123")
        .transport(guest_recorder.clone())
        .build()
        .unwrap();
    let none_recorder = Arc::new(Recorder::new());
    let none = Client::builder(BASE_URL)
        .transport(none_recorder.clone())
        .build()
        .unwrap();
    let mut write = Request::new(Method::Post, "/api/v1/fragments");
    write.json(json!({"title": "A title"}));

    for (client, recorder, request) in [
        (
            &bearer,
            &bearer_recorder,
            Request::new(Method::Get, "/api/v1/tags"),
        ),
        (&bearer, &bearer_recorder, write),
        (
            &guest,
            &guest_recorder,
            Request::new(Method::Get, "/api/v1/intake"),
        ),
        (
            &none,
            &none_recorder,
            Request::new(Method::Get, "/api/v1/tags"),
        ),
    ] {
        client.send(request).await.unwrap();

        let sent = recorder.last().unwrap();
        assert_eq!(user_agents(&sent), vec![name.as_str()]);
    }
}

#[tokio::test]
async fn a_call_is_sent_once() {
    let later = || vec![("retry-after".to_owned(), "0".to_owned())];
    let outcomes: Vec<(&str, Option<Response>)> = vec![
        ("a request that did not complete", None),
        ("a 408", Some(Response::new(408, Vec::new(), "not now"))),
        ("a 425", Some(Response::new(425, Vec::new(), "not now"))),
        (
            "a 429 that names a time to come back",
            Some(Response::new(429, later(), "not now")),
        ),
        ("a 500", Some(Response::new(500, Vec::new(), "not now"))),
        ("a 502", Some(Response::new(502, Vec::new(), "not now"))),
        (
            "a 503 that names a time to come back",
            Some(Response::new(503, later(), "not now")),
        ),
        ("a 504", Some(Response::new(504, Vec::new(), "not now"))),
    ];

    for (outcome, answer) in outcomes {
        for method in [Method::Get, Method::Post] {
            let (client, recorder) = recorded();
            let transport_failed = answer.is_none();
            match answer.clone() {
                Some(response) => recorder.answer(response),
                None => recorder.fail("the line went dead"),
            };
            let mut request = Request::new(method, "/api/v1/fragments");
            if method == Method::Post {
                request.json(json!({"title": "A title"}));
            }

            let error = client.send(request).await.unwrap_err();

            assert_eq!(
                matches!(error, Error::Transport(_)),
                transport_failed,
                "{outcome}: {error:?}"
            );
            assert_eq!(recorder.requests().len(), 1, "{outcome}, {method:?}");
        }
    }
}
