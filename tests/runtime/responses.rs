//! Contract section 6: how a method reads its return value out of a 2xx response.

use serde::Deserialize;
use serde_json::{Value, json};
use splicewire_connector::{Error, Response};

#[derive(Debug, Deserialize, PartialEq)]
struct Tenant {
    id: String,
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize, PartialEq)]
struct Summary {
    total: Option<i64>,
}

fn answer(body: Value) -> Response {
    Response::with_json(200, &body)
}

/// The message and the response of a decode error.
fn decode_error<T: std::fmt::Debug>(result: Result<T, Error>) -> (String, Response) {
    match result {
        Err(Error::Decode { message, response }) => (message, response),
        other => panic!("expected a decode error, got {other:?}"),
    }
}

#[test]
fn a_record_is_read_from_the_data_envelope() {
    let tenant: Tenant = answer(json!({"data": {"id": "t1", "name": "Acme", "extra": true}}))
        .data()
        .unwrap();

    assert_eq!(
        tenant,
        Tenant {
            id: "t1".to_owned(),
            name: Some("Acme".to_owned())
        }
    );
}

#[test]
fn an_optional_member_reads_missing_and_null_alike() {
    let missing: Tenant = answer(json!({"data": {"id": "t1"}})).data().unwrap();
    let null: Tenant = answer(json!({"data": {"id": "t1", "name": null}}))
        .data()
        .unwrap();

    assert_eq!(missing.name, None);
    assert_eq!(null, missing);
}

#[test]
fn a_missing_required_member_is_a_decode_error_that_carries_the_response() {
    let response = answer(json!({"data": {"name": "Acme"}}));
    let (message, carried) = decode_error(response.clone().data::<Tenant>());

    assert!(message.starts_with("data: "), "{message}");
    assert!(message.contains("id"), "{message}");
    assert_eq!(carried, response);
}

#[test]
fn a_missing_envelope_reads_as_an_empty_record() {
    for body in [json!({}), json!({"data": null}), json!({"message": "ok"})] {
        assert_eq!(answer(body).data::<Summary>().unwrap(), Summary::default());
    }

    let empty = Response::new(204, Vec::new(), Vec::new());
    assert_eq!(empty.data::<Summary>().unwrap(), Summary::default());

    let (message, _) = decode_error(answer(json!({})).data::<Tenant>());
    assert!(message.contains("id"), "{message}");
}

#[test]
fn a_list_is_read_from_the_data_envelope() {
    let tenants: Vec<Tenant> = answer(json!({
        "data": [{"id": "t1"}, {"id": "t2", "name": "Two"}],
        "meta": {"total": 2},
    }))
    .data_list()
    .unwrap();

    assert_eq!(tenants.len(), 2);
    assert_eq!(
        tenants[1],
        Tenant {
            id: "t2".to_owned(),
            name: Some("Two".to_owned())
        }
    );
}

#[test]
fn a_missing_list_is_empty() {
    for body in [json!({}), json!({"data": null}), json!({"data": []})] {
        assert_eq!(answer(body).data_list::<Tenant>().unwrap(), Vec::new());
    }
}

#[test]
fn a_list_that_does_not_decode_is_a_decode_error() {
    let (message, _) = decode_error(answer(json!({"data": {"id": "t1"}})).data_list::<Tenant>());
    assert_eq!(message, "data is not a list");

    let (message, _) =
        decode_error(answer(json!({"data": [{"id": "t1"}, {"name": "x"}]})).data_list::<Tenant>());
    assert!(message.starts_with("data[1]: "), "{message}");
}

#[test]
fn a_body_that_is_not_json_is_a_decode_error() {
    let response = Response::new(200, Vec::new(), "<html>");

    decode_error(response.clone().data::<Tenant>());
    decode_error(response.clone().data_list::<Tenant>());
    decode_error(response.clone().value_at(None, &[]));
    decode_error(response.clone().string_at(None, &[]));
    decode_error(response.decode::<Tenant>());
}

#[test]
fn the_whole_body_can_be_decoded() {
    let tenant: Tenant = answer(json!({"id": "t1"})).decode().unwrap();

    assert_eq!(tenant.id, "t1");
}

#[test]
fn untyped_json_is_taken_at_a_dotted_path() {
    let body = json!({
        "data": {"result": {"status": "done", "items": [{"id": 1}, {"id": 2}]}},
        "a.b": {"literal": true},
    });

    assert_eq!(answer(body.clone()).value_at(None, &[]).unwrap(), body);
    assert_eq!(
        answer(body.clone())
            .value_at(Some("data.result"), &[])
            .unwrap(),
        json!({"status": "done", "items": [{"id": 1}, {"id": 2}]})
    );
    assert_eq!(
        answer(body.clone())
            .value_at(Some("data.result.items.1"), &[])
            .unwrap(),
        json!({"id": 2})
    );
    assert_eq!(
        answer(body).value_at(Some("a.b"), &[]).unwrap(),
        json!({"literal": true})
    );
}

#[test]
fn a_value_that_is_not_a_list_or_an_object_reads_as_an_empty_list() {
    let body = json!({"data": {"count": 3, "items": [1, 2]}});

    assert_eq!(
        answer(body.clone())
            .value_at(Some("data.missing"), &[])
            .unwrap(),
        json!([])
    );
    assert_eq!(
        answer(body.clone())
            .value_at(Some("data.count"), &[])
            .unwrap(),
        json!([])
    );
    assert_eq!(
        answer(body.clone())
            .value_at(Some("data.items.01"), &[])
            .unwrap(),
        json!([])
    );
    assert_eq!(
        answer(body).value_at(Some("data.items.7"), &[]).unwrap(),
        json!([])
    );
}

#[test]
fn a_required_member_must_be_a_non_empty_string() {
    let found = answer(json!({"asOf": "2026-12-06", "rows": []}));
    assert_eq!(
        found.value_at(None, &["asOf"]).unwrap(),
        json!({"asOf": "2026-12-06", "rows": []})
    );

    for body in [
        json!({"rows": []}),
        json!({"asOf": ""}),
        json!({"asOf": 3}),
        json!({"asOf": null}),
    ] {
        let (message, _) = decode_error(answer(body).value_at(None, &["asOf"]));

        assert_eq!(message, "the response requires a non-empty string at asOf");
    }

    let (message, _) = decode_error(answer(json!({"data": 3})).value_at(Some("data"), &["asOf"]));
    assert_eq!(message, "the response requires a non-empty string at asOf");
}

#[test]
fn a_string_is_taken_at_a_dotted_path() {
    let url = answer(json!({"data": {"url": "https://files.example.test/a"}}))
        .string_at(Some("data.url"), &[])
        .unwrap();

    assert_eq!(url, "https://files.example.test/a");
    assert_eq!(
        answer(json!("whole")).string_at(None, &[]).unwrap(),
        "whole"
    );
}

#[test]
fn anything_but_a_non_empty_string_is_a_decode_error() {
    for body in [
        json!({"data": {}}),
        json!({"data": {"url": ""}}),
        json!({"data": {"url": 3}}),
    ] {
        let (message, _) = decode_error(answer(body).string_at(Some("data.url"), &[]));

        assert_eq!(
            message,
            "the response requires a non-empty string at data.url"
        );
    }

    let (message, _) = decode_error(answer(json!({})).string_at(None, &[]));
    assert_eq!(
        message,
        "the response requires a non-empty string at the body"
    );
}

#[test]
fn a_raw_response_keeps_status_headers_and_bytes() {
    let response = Response::new(
        206,
        vec![
            ("Content-Type".to_owned(), "audio/wav".to_owned()),
            ("X-Total".to_owned(), "40".to_owned()),
        ],
        vec![0_u8, 159, 146, 150],
    );

    assert!(response.is_success());
    assert_eq!(response.status, 206);
    assert_eq!(response.header("content-type"), Some("audio/wav"));
    assert_eq!(response.header("x-total"), Some("40"));
    assert_eq!(response.header("etag"), None);
    assert_eq!(response.body, [0, 159, 146, 150]);
    assert_eq!(response.text().chars().count(), 4);
}

#[test]
fn only_200_to_299_is_success() {
    for status in [200, 201, 204, 299] {
        assert!(
            Response::new(status, Vec::new(), "").is_success(),
            "{status}"
        );
    }

    for status in [100, 199, 300, 304, 400, 404, 500] {
        assert!(
            !Response::new(status, Vec::new(), "").is_success(),
            "{status}"
        );
    }
}

#[test]
fn a_found_value_is_checked_one_required_member_at_a_time() {
    let body = json!({"data": {"token": "abc", "kind": "", "n": 3}});

    let found = answer(body.clone())
        .find_at("data")
        .unwrap()
        .requires("token")
        .unwrap();

    assert_eq!(found.json(), json!({"token": "abc", "kind": "", "n": 3}));

    for member in ["kind", "n", "missing"] {
        let found = answer(body.clone()).find_at("data").unwrap();
        let (message, response) = decode_error(found.requires(member));

        assert_eq!(
            message,
            format!("the response requires a non-empty string at {member}")
        );
        assert_eq!(response.status, 200);
    }
}

#[test]
fn a_found_value_reads_as_json_or_as_a_string() {
    let whole = answer(json!({"a": [1]})).find().unwrap();

    assert_eq!(whole.json(), json!({"a": [1]}));

    let scalar = answer(json!({"a": 1})).find_at("a").unwrap();

    assert_eq!(scalar.json(), json!([]));

    let nowhere = answer(json!({"a": 1})).find_at("b.c").unwrap();

    assert_eq!(nowhere.json(), json!([]));

    let string = answer(json!({"a": {"b": "x"}})).find_at("a.b").unwrap();

    assert_eq!(string.string().unwrap(), "x");

    let (message, _) = decode_error(answer(json!({"a": 1})).find_at("a").unwrap().string());

    assert_eq!(message, "the response requires a non-empty string at a");

    let (message, _) = decode_error(answer(json!({"a": 1})).find().unwrap().string());

    assert_eq!(
        message,
        "the response requires a non-empty string at the body"
    );
}

#[test]
fn finding_in_a_body_that_is_not_json_is_a_decode_error() {
    let (_, response) = decode_error(Response::new(200, Vec::new(), "<html>").find());

    assert_eq!(response.body, b"<html>");

    decode_error(Response::new(200, Vec::new(), "<html>").find_at("data"));
}
