//! Contract section 7: how a client is built, which token it sends, and what it refuses.

use std::sync::Arc;
use std::time::Duration;

use splicewire_connector::runtime::{DEFAULT_CONNECT_TIMEOUT, DEFAULT_TIMEOUT};
use splicewire_connector::{Client, Error, Method, Recorder, Request};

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
