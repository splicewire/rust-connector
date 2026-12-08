//! Contract sections 3 and 4: the one-statement helpers a generated request builder and method are written with.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use splicewire_connector::runtime::{bind, bind_required};
use splicewire_connector::{Body, Error, File, Method, Request};

use super::{recorded, sent};

fn pairs(request: &Request) -> Vec<(&str, &str)> {
    request
        .query_pairs()
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// The message of a configuration error.
fn config_error<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Config(message)) => message,
        other => panic!("expected a configuration error, got {other:?}"),
    }
}

/// The JSON body of a request.
fn json_body(request: &Request) -> &Value {
    match request.body() {
        Body::Json(value) => value,
        other => panic!("expected a JSON body, got {other:?}"),
    }
}

#[tokio::test]
async fn a_path_argument_is_written_into_its_placeholder() {
    let mut request = Request::new(Method::Get, "/api/v1/things/{id}/notes/{note}");
    request.path_arg("id", "a b/c").unwrap();
    request.path_arg("note", &7_i64).unwrap();

    let request = sent(request).await;

    assert_eq!(request.path(), "/api/v1/things/a%20b%2Fc/notes/7");
    assert_eq!(
        request.url(),
        "https://api.example.test/api/v1/things/a%20b%2Fc/notes/7"
    );
}

#[test]
fn a_path_argument_that_is_not_one_segment_is_refused_in_a_placeholder_too() {
    for given in ["", ".", ".."] {
        let mut request = Request::new(Method::Get, "/api/v1/things/{id}");
        let message = config_error(request.path_arg("id", given));

        assert!(message.contains("path argument"), "{message}");
        assert_eq!(request.path(), "/api/v1/things/{id}");
    }
}

#[test]
fn a_path_argument_the_path_does_not_hold_is_a_configuration_error() {
    let mut request = Request::new(Method::Get, "/api/v1/things/{id}");
    let message = config_error(request.path_arg("thing", "t1"));

    assert_eq!(
        message,
        "the path /api/v1/things/{id} has no argument thing"
    );
}

#[tokio::test]
async fn a_path_with_an_argument_that_was_not_given_is_not_sent() {
    let (client, recorder) = recorded();
    let request = Request::new(Method::Get, "/api/v1/things/{id}");

    let message = config_error(client.send(request).await);

    assert_eq!(
        message,
        "the path /api/v1/things/{id} has an argument that was not given"
    );
    assert!(recorder.requests().is_empty());
}

#[tokio::test]
async fn an_unset_query_argument_with_a_default_sends_the_default() {
    let format: Option<String> = None;
    let page: Option<i64> = Some(3);
    let deep: Option<bool> = None;

    let mut request = Request::new(Method::Get, "/api/v1/things");
    request
        .query_or("format", &format, "html")
        .query_or("page", &page, &1_i64)
        .query_or("deep", &deep, &true);

    let request = sent(request).await;

    assert_eq!(
        pairs(&request),
        [("format", "html"), ("page", "3"), ("deep", "1")]
    );
}

#[tokio::test]
async fn an_unset_list_or_family_sends_nothing() {
    let no_tags: Option<Vec<String>> = None;
    let ids = Some(vec!["a".to_owned(), "b".to_owned()]);
    let no_sort: Option<BTreeMap<String, String>> = None;
    let filter = Some(BTreeMap::from([("kind".to_owned(), "x".to_owned())]));

    let mut request = Request::new(Method::Get, "/api/v1/things");
    request
        .query_list_opt("tags", &no_tags)
        .query_list_opt("ids", &ids)
        .query_family_opt("sort", &no_sort)
        .query_family_opt("filter", &filter);

    let request = sent(request).await;

    assert_eq!(
        pairs(&request),
        [("ids[0]", "a"), ("ids[1]", "b"), ("filter[kind]", "x")]
    );
}

#[tokio::test]
async fn every_body_argument_is_a_member_and_an_unset_one_is_null() {
    let note: Option<String> = None;
    let weight: Option<i64> = Some(4);
    let tags = vec!["a".to_owned()];

    let mut request = Request::new(Method::Post, "/api/v1/things");
    request.member("name", "Demo").unwrap();
    request.member("note", &note).unwrap();
    request.member("weight", &weight).unwrap();
    request.member("tags", &tags).unwrap();

    let request = sent(request).await;

    assert_eq!(
        json_body(&request),
        &json!({"name": "Demo", "note": null, "weight": 4, "tags": ["a"]})
    );
    assert_eq!(request.header("content-type"), Some("application/json"));
}

#[tokio::test]
async fn an_unset_member_with_a_default_sends_the_default() {
    let mode: Option<String> = None;
    let count: Option<i64> = None;
    let limit: Option<i64> = Some(9);
    let rows: Option<Vec<Value>> = None;
    let meta: Option<Value> = Some(json!({"a": 1}));

    let mut request = Request::new(Method::Post, "/api/v1/things");
    request.member_or("mode", &mode, "two_stem").unwrap();
    request.member_or("count", &count, &2_i64).unwrap();
    request.member_or("limit", &limit, &5_i64).unwrap();
    request.member_or_json("rows", &rows, "[]").unwrap();
    request.member_or_json("meta", &meta, "[]").unwrap();

    let request = sent(request).await;

    assert_eq!(
        json_body(&request),
        &json!({"mode": "two_stem", "count": 2, "limit": 9, "rows": [], "meta": {"a": 1}})
    );
}

#[test]
fn an_unset_value_that_is_not_json_is_a_configuration_error() {
    let rows: Option<Vec<Value>> = None;

    let mut request = Request::new(Method::Post, "/api/v1/things");
    let message = config_error(request.member_or_json("rows", &rows, "[nope"));

    // The value is the generated code's own text. What the JSON reader says of it is left out.
    assert_eq!(message, "the unset value [nope is not JSON");
    assert_eq!(request.body(), &Body::None);

    let message = config_error(request.payload_or_json(&rows, "[nope"));

    assert_eq!(message, "the unset value [nope is not JSON");
}

#[tokio::test]
async fn a_collapsed_body_is_its_one_argument() {
    let rows = vec![json!({"a": 1}), json!("b")];

    let mut request = Request::new(Method::Put, "/api/v1/things/t1/rows");
    request.payload(&rows).unwrap();

    assert_eq!(json_body(&sent(request).await), &json!([{"a": 1}, "b"]));

    let unset: Option<Value> = None;
    let mut request = Request::new(Method::Put, "/api/v1/things/t1/rows");
    request.payload_or_json(&unset, "[]").unwrap();

    assert_eq!(json_body(&sent(request).await), &json!([]));

    let set = Some(json!({"k": true}));
    let mut request = Request::new(Method::Put, "/api/v1/things/t1/rows");
    request.payload_or_json(&set, "[]").unwrap();

    assert_eq!(json_body(&sent(request).await), &json!({"k": true}));
}

/// Section 10 of the contract lists this as a difference from the PHP client's bytes. PHP holds a record, a map and
/// an untyped object as an array and writes an empty one as `[]`. Here a value that is given is written as what it
/// is, so each of the three is `{}` when it holds nothing. An argument left unset is another thing: it sends its
/// unset value, which is `[]` in all three clients. The wire corpus keeps its values from being empty, so this test
/// is what holds the difference.
#[tokio::test]
async fn a_given_record_map_or_object_that_holds_nothing_is_an_empty_object() {
    #[derive(Default, serde::Serialize)]
    struct Record {
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    }

    let map: Option<BTreeMap<String, String>> = Some(BTreeMap::new());
    let object: Option<Value> = Some(json!({}));
    let list: Option<Vec<String>> = Some(Vec::new());
    let unset_map: Option<BTreeMap<String, String>> = None;
    let unset_list: Option<Vec<String>> = None;

    let mut request = Request::new(Method::Post, "/api/v1/things");
    request.member("record", &Record::default()).unwrap();
    request.member_or_json("map", &map, "[]").unwrap();
    request.member_or_json("object", &object, "[]").unwrap();
    request.member_or_json("list", &list, "[]").unwrap();
    request
        .member_or_json("unsetMap", &unset_map, "[]")
        .unwrap();
    request
        .member_or_json("unsetList", &unset_list, "[]")
        .unwrap();

    let written = sent(request).await.body_bytes();

    assert_eq!(
        String::from_utf8_lossy(&written),
        r#"{"list":[],"map":{},"object":{},"record":{},"unsetList":[],"unsetMap":[]}"#
    );

    let mut request = Request::new(Method::Put, "/api/v1/things/t1/settings");
    request
        .payload_or_json(&Some(Record::default()), "[]")
        .unwrap();

    assert_eq!(sent(request).await.body_bytes(), b"{}");

    let mut request = Request::new(Method::Put, "/api/v1/things/t1/settings");
    request.payload_or_json(&map, "[]").unwrap();

    assert_eq!(sent(request).await.body_bytes(), b"{}");

    let mut request = Request::new(Method::Put, "/api/v1/things/t1/settings");
    request.payload_or_json(&object, "[]").unwrap();

    assert_eq!(sent(request).await.body_bytes(), b"{}");
}

#[tokio::test]
async fn a_multipart_body_is_built_a_part_at_a_time() {
    let title = Some("Demo take".to_owned());
    let note: Option<String> = None;
    let kind: Option<String> = None;
    let tags = vec!["a".to_owned(), "b".to_owned()];
    let no_labels: Option<Vec<String>> = None;
    let labels = Some(vec!["l".to_owned()]);
    let marks = Some(vec![json!("x"), json!(7)]);
    let no_marks: Option<Vec<Value>> = None;

    let mut request = Request::new(Method::Post, "/api/v1/media");
    request
        .file("file", File::new("take 1.wav", b"RIFF".to_vec()))
        .part("id", "t1")
        .part("public", &true)
        .part_opt("title", &title)
        .part_opt("note", &note)
        .part_or("kind", &kind, "stem")
        .part_list("tags", &tags)
        .part_list_opt("labels", &no_labels)
        .part_list_opt("labels", &labels);
    request.part_values("marks", &[json!("m")]).unwrap();
    request.part_values_opt("marks", &marks).unwrap();
    request.part_values_opt("skipped", &no_marks).unwrap();

    let request = sent(request).await;
    let Body::Multipart(parts) = request.body() else {
        panic!("expected a multipart body, got {:?}", request.body());
    };

    let written: Vec<String> = parts
        .iter()
        .map(|part| format!("{}={}", part.name, String::from_utf8_lossy(&part.content)))
        .collect();

    assert_eq!(
        written,
        [
            "file=RIFF",
            "id=t1",
            "public=1",
            "title=Demo take",
            "kind=stem",
            "tags=a",
            "tags=b",
            "labels=l",
            "marks=m",
            "marks=x",
            "marks=7",
        ]
    );
    assert_eq!(parts[0].file_name.as_deref(), Some("take 1.wav"));
    assert!(parts[1..].iter().all(|part| part.file_name.is_none()));
    assert!(
        request
            .header("content-type")
            .is_some_and(|value| value.starts_with("multipart/form-data; boundary="))
    );
}

#[test]
fn a_json_value_with_no_one_spelling_in_a_part_is_a_configuration_error() {
    for value in [
        json!(null),
        json!(true),
        json!(1.5),
        json!(["a"]),
        json!({"a": 1}),
    ] {
        let mut request = Request::new(Method::Post, "/api/v1/media");
        let message = config_error(request.part_values("marks", std::slice::from_ref(&value)));

        assert!(
            message.starts_with("the part marks cannot hold"),
            "{message}"
        );
    }
}

#[test]
fn a_bound_argument_takes_the_bound_value() {
    let mut format: Option<String> = None;
    bind("format", &mut format, "structured").unwrap();

    assert_eq!(format.as_deref(), Some("structured"));

    // The caller may give the bound value themselves.
    bind("format", &mut format, "structured").unwrap();

    assert_eq!(format.as_deref(), Some("structured"));

    let mut deep = Some(true);
    bind("deep", &mut deep, true).unwrap();

    assert_eq!(deep, Some(true));

    let mut page: Option<i64> = None;
    bind("page", &mut page, 2_i64).unwrap();

    assert_eq!(page, Some(2));

    let kind = "rules".to_owned();
    bind_required("kind", &kind, "rules").unwrap();
}

#[test]
fn a_bound_argument_set_to_another_value_is_a_configuration_error() {
    let mut format = Some("html".to_owned());
    let message = config_error(bind("format", &mut format, "structured"));

    assert_eq!(
        message,
        "format is fixed by this method and was set to another value"
    );
    assert_eq!(format.as_deref(), Some("html"));

    let kind = "other".to_owned();
    let message = config_error(bind_required("kind", &kind, "rules"));

    assert_eq!(
        message,
        "kind is fixed by this method and was set to another value"
    );
}
