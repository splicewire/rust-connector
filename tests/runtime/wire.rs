//! Contract section 4: what a request looks like on the wire.

use std::collections::BTreeMap;

use serde_json::json;
use splicewire_connector::runtime::{path_segment, to_json};
use splicewire_connector::{Body, Error, File, Method, Part, Request, Scalar};

use super::sent;

fn pairs(request: &Request) -> Vec<(&str, &str)> {
    request
        .query_pairs()
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

#[tokio::test]
async fn the_url_is_the_base_url_then_the_path() {
    let request = sent(Request::new(Method::Get, "/api/v1/tags")).await;

    assert_eq!(request.url(), "https://api.example.test/api/v1/tags");
    assert_eq!(request.method().as_str(), "GET");
    assert_eq!(request.path(), "/api/v1/tags");
}

#[test]
fn every_method_has_its_wire_name() {
    let names: Vec<&str> = [
        Method::Get,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Delete,
    ]
    .into_iter()
    .map(Method::as_str)
    .collect();

    assert_eq!(names, ["GET", "POST", "PUT", "PATCH", "DELETE"]);
}

#[test]
fn a_path_argument_is_one_percent_encoded_segment() {
    assert_eq!(path_segment("9f1c-ab").unwrap(), "9f1c-ab");
    assert_eq!(path_segment("a/b").unwrap(), "a%2Fb");
    assert_eq!(path_segment("a b?c#d").unwrap(), "a%20b%3Fc%23d");
    assert_eq!(path_segment("50%").unwrap(), "50%25");
    assert_eq!(path_segment("naïve").unwrap(), "na%C3%AFve");
    assert_eq!(path_segment("v1.2_x~y").unwrap(), "v1.2_x~y");
    assert_eq!(path_segment(&42_i64).unwrap(), "42");
    assert_eq!(path_segment(&String::from("x y")).unwrap(), "x%20y");
}

#[test]
fn a_path_argument_that_is_not_one_segment_is_refused() {
    for given in ["", ".", ".."] {
        match path_segment(given) {
            Err(Error::Config(message)) => assert!(message.contains("path argument"), "{message}"),
            other => panic!("{given:?} should be refused, got {other:?}"),
        }
    }
}

#[test]
fn scalars_have_one_wire_spelling() {
    assert_eq!("as written".wire(), "as written");
    assert_eq!(String::from("owned").wire(), "owned");
    assert_eq!(42_i64.wire(), "42");
    assert_eq!((-7_i64).wire(), "-7");
    assert_eq!(true.wire(), "1");
    assert_eq!(false.wire(), "0");
    assert_eq!(1.0_f64.wire(), "1");
    assert_eq!(1.5_f64.wire(), "1.5");
    assert_eq!(0.1_f64.wire(), "0.1");
    assert_eq!((-2.0_f64).wire(), "-2");
}

#[tokio::test]
async fn query_arguments_are_sent_in_their_wire_spelling() {
    let mut request = Request::new(Method::Get, "/api/v1/fragments");
    request
        .query("q", "two words")
        .query("page", &2_i64)
        .query("archived", &false)
        .query("pinned", &true)
        .query("threshold", &1.0_f64);

    let request = sent(request).await;

    assert_eq!(
        pairs(&request),
        [
            ("q", "two words"),
            ("page", "2"),
            ("archived", "0"),
            ("pinned", "1"),
            ("threshold", "1"),
        ]
    );
    assert_eq!(
        request.url(),
        "https://api.example.test/api/v1/fragments?q=two%20words&page=2&archived=0&pinned=1&threshold=1"
    );
}

#[tokio::test]
async fn an_unset_query_argument_is_not_sent() {
    let page: Option<i64> = None;
    let search: Option<String> = Some("x".to_owned());

    let mut request = Request::new(Method::Get, "/api/v1/fragments");
    request
        .query_opt("page", page.as_ref())
        .query_opt("q", search.as_deref());

    let request = sent(request).await;

    assert_eq!(pairs(&request), [("q", "x")]);
}

#[tokio::test]
async fn a_list_is_sent_with_an_index_per_element() {
    let mut request = Request::new(Method::Get, "/api/v1/fragments");
    request
        .query_list("ids", &["a", "b"])
        .query_list("sizes", &[3_i64, 4]);
    request.query_list::<String>("none", &[]);

    let request = sent(request).await;

    assert_eq!(
        pairs(&request),
        [
            ("ids[0]", "a"),
            ("ids[1]", "b"),
            ("sizes[0]", "3"),
            ("sizes[1]", "4")
        ]
    );
    assert_eq!(
        request.url(),
        "https://api.example.test/api/v1/fragments?ids%5B0%5D=a&ids%5B1%5D=b&sizes%5B0%5D=3&sizes%5B1%5D=4"
    );
}

#[tokio::test]
async fn a_family_is_sent_as_prefix_key_value() {
    let filter = BTreeMap::from([
        ("status".to_owned(), "open".to_owned()),
        ("owner".to_owned(), "a&b".to_owned()),
    ]);

    let mut request = Request::new(Method::Get, "/api/v1/fragments");
    request
        .query("page", &2_i64)
        .query_family("filter", &filter);

    let request = sent(request).await;

    assert_eq!(
        pairs(&request),
        [
            ("page", "2"),
            ("filter[owner]", "a&b"),
            ("filter[status]", "open")
        ]
    );
    assert!(
        request
            .url()
            .ends_with("?page=2&filter%5Bowner%5D=a%26b&filter%5Bstatus%5D=open")
    );
}

#[tokio::test]
async fn a_request_with_no_body_sends_no_body_and_no_content_type() {
    let request = sent(Request::new(Method::Delete, "/api/v1/fragments/1")).await;

    assert_eq!(request.body(), &Body::None);
    assert_eq!(request.content_type(), None);
    assert_eq!(request.header("content-type"), None);
    assert!(request.body_bytes().is_empty());
}

#[tokio::test]
async fn a_json_body_holds_every_member_it_was_given() {
    let mut request = Request::new(Method::Patch, "/api/v1/fragments/1");
    request.json(json!({"name": "x", "slug": null, "tags": []}));

    let request = sent(request).await;

    assert_eq!(request.header("content-type"), Some("application/json"));
    let body: serde_json::Value = serde_json::from_slice(&request.body_bytes()).unwrap();
    assert_eq!(body, json!({"name": "x", "slug": null, "tags": []}));
}

#[tokio::test]
async fn a_collapsed_body_is_sent_as_given() {
    let mut request = Request::new(Method::Post, "/api/v1/tags");
    request.json(json!(["a", "b"]));

    let request = sent(request).await;

    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.body_bytes(), br#"["a","b"]"#);
}

#[test]
fn an_argument_becomes_a_json_member() {
    #[derive(serde::Serialize)]
    struct Options {
        depth: i64,
    }

    assert_eq!(to_json("x").unwrap(), json!("x"));
    assert_eq!(to_json(&Some(3_i64)).unwrap(), json!(3));
    assert_eq!(to_json(&None::<String>).unwrap(), json!(null));
    assert_eq!(to_json(&Options { depth: 2 }).unwrap(), json!({"depth": 2}));
}

#[test]
fn an_argument_that_is_not_json_is_a_configuration_error() {
    let unkeyed = BTreeMap::from([((1_i64, 2_i64), "x")]);

    assert!(matches!(to_json(&unkeyed), Err(Error::Config(_))));
}

#[tokio::test]
async fn a_multipart_body_is_one_part_per_value() {
    let pinned = true;
    let note: Option<String> = None;

    let mut parts = vec![
        Part::text("title", "Demo take"),
        Part::text("pinned", &pinned),
    ];
    parts.extend(["a", "b"].iter().map(|tag| Part::text("tags", tag)));
    parts.extend(note.as_ref().map(|note| Part::text("note", note)));
    parts.push(Part::file(
        "file",
        File::new("take 1.wav", b"RIFF\x00\x01".to_vec()).with_content_type("audio/wav"),
    ));

    let mut request = Request::new(Method::Post, "/api/v1/media");
    request.multipart(parts);

    let request = sent(request).await;

    assert_eq!(
        request.header("content-type"),
        Some("multipart/form-data; boundary=splicewire-boundary-0000")
    );

    let expected = [
        "--splicewire-boundary-0000\r\n",
        "Content-Disposition: form-data; name=\"title\"\r\n\r\nDemo take\r\n",
        "--splicewire-boundary-0000\r\n",
        "Content-Disposition: form-data; name=\"pinned\"\r\n\r\n1\r\n",
        "--splicewire-boundary-0000\r\n",
        "Content-Disposition: form-data; name=\"tags\"\r\n\r\na\r\n",
        "--splicewire-boundary-0000\r\n",
        "Content-Disposition: form-data; name=\"tags\"\r\n\r\nb\r\n",
        "--splicewire-boundary-0000\r\n",
        "Content-Disposition: form-data; name=\"file\"; filename=\"take 1.wav\"\r\n",
        "Content-Type: audio/wav\r\n\r\nRIFF\x00\x01\r\n",
        "--splicewire-boundary-0000--\r\n",
    ]
    .concat();

    assert_eq!(request.body_bytes(), expected.as_bytes());
}

#[test]
fn a_file_with_no_media_type_is_sent_as_bytes() {
    let part = Part::file("file", File::new("notes.bin", vec![1, 2, 3]));

    assert_eq!(part.file_name.as_deref(), Some("notes.bin"));
    assert_eq!(
        part.content_type.as_deref(),
        Some("application/octet-stream")
    );
    assert_eq!(part.content, [1, 2, 3]);
}

#[test]
fn the_boundary_occurs_in_no_part() {
    let mut request = Request::new(Method::Post, "/api/v1/media");
    request.multipart(vec![
        Part::text("a", "holds splicewire-boundary-0000 inside"),
        Part::file(
            "file",
            File::new("x.bin", b"--splicewire-boundary-0001--".to_vec()),
        ),
    ]);

    assert_eq!(
        request.content_type().as_deref(),
        Some("multipart/form-data; boundary=splicewire-boundary-0002")
    );

    let body = request.body_bytes();
    assert!(body.starts_with(b"--splicewire-boundary-0002\r\n"));
    assert!(body.ends_with(b"--splicewire-boundary-0002--\r\n"));
}

#[test]
fn a_part_name_cannot_end_its_own_header() {
    let mut request = Request::new(Method::Post, "/api/v1/media");
    request.multipart(vec![Part::file(
        "fi\"le",
        File::new("a\"b\r\nc.txt", b"x".to_vec()).with_content_type("text/plain\r\nX-Evil: 1"),
    )]);

    let body = String::from_utf8(request.body_bytes()).unwrap();

    assert!(
        body.contains("name=\"fi%22le\"; filename=\"a%22b%0D%0Ac.txt\"\r\n"),
        "{body}"
    );
    assert!(
        body.contains("Content-Type: text/plainX-Evil: 1\r\n\r\nx\r\n"),
        "{body}"
    );
}

#[test]
fn an_unsent_request_can_be_read() {
    let mut request = Request::new(Method::Get, "api/v1/tags");
    request.query("page", &2_i64);

    assert_eq!(request.path(), "/api/v1/tags");
    assert_eq!(request.url(), "/api/v1/tags?page=2");
    assert!(request.headers().is_empty());
    assert!(request.refusals().is_empty());
}
