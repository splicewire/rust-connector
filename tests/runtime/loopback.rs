//! The default transport, checked against a listener on `127.0.0.1`: the bytes it writes are the request's, and the
//! response it returns is the bytes it read. Nothing here leaves the machine.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::json;
use splicewire_connector::{Client, Error, File, Method, Part, Request};

/// What the listener does once it has read the request.
enum Reply {
    /// Writes these bytes and closes the connection.
    Answer(&'static str),
    /// Writes nothing, and keeps the connection open until the test drops the sender.
    Silence(Receiver<()>),
}

/// Serves one connection: reads one request, replies, and returns the request's bytes.
fn serve_once(reply: Reply) -> (String, JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port is free");
    let address = listener.local_addr().expect("the listener has an address");

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("the client connects");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("a read timeout can be set");

        let request = read_request(&mut stream);

        match reply {
            Reply::Answer(answer) => stream
                .write_all(answer.as_bytes())
                .expect("the answer is written"),
            Reply::Silence(released) => {
                let _ = released.recv();
            }
        }

        request
    });

    (format!("http://{address}"), server)
}

/// Serves one connection and answers it with `answer`.
fn answering(answer: &'static str) -> (String, JoinHandle<Vec<u8>>) {
    serve_once(Reply::Answer(answer))
}

/// One HTTP/1.1 request: the head, then as many body bytes as `content-length` says.
fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    let mut chunk = [0_u8; 4096];

    loop {
        if let Some(head_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&request[..head_end]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map_or(0, |value| {
                    value
                        .trim()
                        .parse::<usize>()
                        .expect("a numeric content-length")
                });

            if request.len() >= head_end + 4 + length {
                return request;
            }
        }

        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return request,
            Ok(read) => request.extend_from_slice(&chunk[..read]),
        }
    }
}

/// A client that goes straight to the listener, whatever proxy the machine is set up with.
fn direct(base_url: &str) -> splicewire_connector::ClientBuilder {
    let reqwest = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("a reqwest client builds");

    Client::builder(base_url).reqwest(reqwest)
}

fn head_and_body(request: &[u8]) -> (String, &[u8]) {
    let head_end = request
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("the request has a head");

    (
        String::from_utf8_lossy(&request[..head_end]).to_ascii_lowercase(),
        &request[head_end + 4..],
    )
}

#[tokio::test]
async fn the_default_transport_sends_a_json_request_and_reads_the_response() {
    let (base_url, server) = answering(concat!(
        "HTTP/1.1 201 Created\r\n",
        "Content-Type: application/json\r\n",
        "X-Request-Id: r-7\r\n",
        "Content-Length: 20\r\n",
        "Connection: close\r\n",
        "\r\n",
        "{\"data\":{\"id\":\"f1\"}}",
    ));

    let client = direct(&base_url).token("secret-token").build().unwrap();
    let mut request = Request::new(Method::Post, "/api/v1/fragments");
    request
        .query("draft", &true)
        .json(json!({"name": "Intro", "slug": null}));

    let response = client.send(request).await.unwrap();

    assert_eq!(response.status, 201);
    assert_eq!(response.header("x-request-id"), Some("r-7"));
    assert_eq!(response.body, br#"{"data":{"id":"f1"}}"#);

    let received = server.join().expect("the listener finished");
    let (head, body) = head_and_body(&received);

    assert!(
        head.starts_with("post /api/v1/fragments?draft=1 http/1.1\r\n"),
        "{head}"
    );
    assert!(head.contains("\r\naccept: application/json"), "{head}");
    assert!(
        head.contains("\r\nauthorization: bearer secret-token"),
        "{head}"
    );
    assert!(
        head.contains("\r\ncontent-type: application/json"),
        "{head}"
    );
    assert!(!head.contains("x-guest-token"), "{head}");
    assert_eq!(body, br#"{"name":"Intro","slug":null}"#);
}

#[tokio::test]
async fn the_default_transport_sends_a_multipart_body_as_the_request_encodes_it() {
    let (base_url, server) =
        answering("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");

    let client = direct(&base_url).guest_token("guest-123").build().unwrap();
    let mut request = Request::new(Method::Post, "/api/v1/intake/files");
    request.multipart(vec![
        Part::text("label", "Evidence"),
        Part::file(
            "file",
            File::new("scan.pdf", b"%PDF-1.7\r\n\x00\xff".to_vec()),
        ),
    ]);
    let expected = request.body_bytes();

    client.send(request).await.unwrap();

    let received = server.join().expect("the listener finished");
    let (head, body) = head_and_body(&received);

    assert!(
        head.contains("\r\ncontent-type: multipart/form-data; boundary=splicewire-boundary-0000"),
        "{head}"
    );
    assert!(head.contains("\r\nx-guest-token: guest-123"), "{head}");
    assert!(!head.contains("authorization"), "{head}");
    assert!(
        head.contains(&format!("\r\ncontent-length: {}", expected.len())),
        "{head}"
    );
    assert_eq!(body, expected);
}

#[tokio::test]
async fn the_default_transport_sends_no_body_and_no_content_type_for_a_bodyless_request() {
    let (base_url, server) = answering("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");

    let client = direct(&base_url).build().unwrap();

    let response = client
        .send(Request::new(Method::Delete, "/api/v1/fragments/a%2Fb"))
        .await
        .unwrap();

    assert_eq!(response.status, 204);
    assert!(response.body.is_empty());

    let received = server.join().expect("the listener finished");
    let (head, body) = head_and_body(&received);

    assert!(
        head.starts_with("delete /api/v1/fragments/a%2fb http/1.1\r\n"),
        "{head}"
    );
    assert!(!head.contains("content-type"), "{head}");
    assert!(!head.contains("authorization"), "{head}");
    assert!(body.is_empty());
}

#[tokio::test]
async fn the_default_transport_returns_an_error_status_for_the_client_to_judge() {
    let (base_url, server) = answering(concat!(
        "HTTP/1.1 422 Unprocessable Entity\r\n",
        "Content-Type: application/json\r\n",
        "Content-Length: 21\r\n",
        "Connection: close\r\n",
        "\r\n",
        "{\"message\":\"Invalid\"}",
    ));

    let client = direct(&base_url).build().unwrap();

    let error = client
        .send(Request::new(Method::Get, "/api/v1/tags"))
        .await
        .unwrap_err();

    assert!(matches!(error, Error::Api(_)), "{error:?}");
    assert_eq!(error.status(), Some(422));
    assert_eq!(
        error.response().map(|r| r.text().into_owned()).as_deref(),
        Some(r#"{"message":"Invalid"}"#)
    );

    server.join().expect("the listener finished");
}

/// The rule is about the client the runtime builds, so this test sends through that client and not through `direct`.
/// A machine whose proxy settings cover `127.0.0.1` has to exempt it to run this test.
#[tokio::test]
async fn the_client_the_runtime_builds_does_not_follow_a_redirect() {
    for (method, sent) in [(Method::Get, "get"), (Method::Post, "post")] {
        let (base_url, server) = answering(concat!(
            "HTTP/1.1 302 Found\r\n",
            "Location: /api/v1/elsewhere\r\n",
            "Content-Length: 0\r\n",
            "Connection: close\r\n",
            "\r\n",
        ));

        let client = Client::guest(&base_url, "guest-123").unwrap();

        let error = client
            .send(Request::new(method, "/api/v1/tags"))
            .await
            .unwrap_err();

        // The listener serves one connection. A client that followed the redirect would not get this answer back.
        assert!(matches!(error, Error::Api(_)), "{sent}: {error:?}");
        assert_eq!(error.status(), Some(302), "{sent}");
        assert_eq!(
            error.response().and_then(|r| r.header("location")),
            Some("/api/v1/elsewhere"),
            "{sent}"
        );

        let received = server.join().expect("the listener finished");
        let (head, _) = head_and_body(&received);

        assert!(
            head.starts_with(&format!("{sent} /api/v1/tags http/1.1\r\n")),
            "{head}"
        );
        assert!(head.contains("x-guest-token: guest-123"), "{head}");
    }
}

#[tokio::test]
async fn a_request_that_outlives_its_timeout_is_a_transport_error() {
    let (release, released) = mpsc::channel();
    let (base_url, server) = serve_once(Reply::Silence(released));

    let client = direct(&base_url)
        .timeout(Duration::from_millis(250))
        .build()
        .unwrap();

    let error = client
        .send(Request::new(Method::Get, "/api/v1/slow"))
        .await
        .unwrap_err();

    assert!(matches!(error, Error::Transport(_)), "{error:?}");

    drop(release);
    let received = server.join().expect("the listener finished");
    let (head, _) = head_and_body(&received);

    assert!(head.starts_with("get /api/v1/slow http/1.1\r\n"), "{head}");
}

#[tokio::test]
async fn a_host_that_refuses_the_connection_is_a_transport_error() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port is free");
    let address = listener.local_addr().expect("the listener has an address");
    drop(listener);

    let client = direct(&format!("http://{address}")).build().unwrap();

    let error = client
        .send(Request::new(Method::Get, "/api/v1/tags"))
        .await
        .unwrap_err();

    assert!(matches!(error, Error::Transport(_)), "{error:?}");
}
