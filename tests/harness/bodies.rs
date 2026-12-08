//! Contract section 9: a JSON body is compared by value. Numbers are compared exactly and none is rounded on the
//! way, the order of an object's members is ignored, and an empty object is not an empty list.

use serde_json::json;
use splicewire_connector::runtime::Body;

use super::replay::{Expected, Json};

fn read(text: &str) -> Json {
    Json::read(text).unwrap_or_else(|error| panic!("{text} was not read: {error}"))
}

/// A JSON body as a file of the corpus records it.
fn recorded(json: &str) -> Expected {
    body(&format!(r#"{{"kind": "json", "json": {json}}}"#))
        .unwrap_or_else(|error| panic!("{json} was not read as a recorded body: {error}"))
}

fn body(text: &str) -> Result<Expected, String> {
    serde_json::from_str(text).map_err(|error| error.to_string())
}

#[test]
fn one_number_written_several_ways_is_one_number() {
    for (one, other) in [
        ("2", "2.0"),
        ("2", "2e0"),
        ("2.0", "2e0"),
        ("1e2", "100"),
        ("1E+2", "100.00"),
        ("-0", "0"),
        ("-0.0e7", "0"),
        ("0.10", "0.1"),
        ("1200e-2", "12"),
        ("-2.50", "-25e-1"),
        ("9007199254740993", "9007199254740993.0"),
        ("18446744073709551615", "1.8446744073709551615e19"),
        ("1e9223372036854775807", "10e9223372036854775806"),
    ] {
        assert_eq!(read(one), read(other));
        assert_eq!(read(other), read(one));
    }
}

#[test]
fn no_number_is_rounded_to_compare_it() {
    for (one, other) in [
        ("9007199254740993", "9007199254740992"),
        ("9007199254740993", "9007199254740992.0"),
        ("9007199254740993", "9.007199254740992e15"),
        ("-9007199254740993", "-9007199254740992"),
        ("-9007199254740993", "-9007199254740992.0"),
        ("85", "85.0000000000000001"),
        ("0.1", "0.1000000000000000055511151231257827"),
        ("9223372036854775807", "9223372036854775806"),
        ("9223372036854775807", "9223372036854775808.0"),
        ("-9223372036854775808", "-9223372036854775809.0"),
        ("18446744073709551615", "1.8446744073709552e19"),
        ("1e400", "2e400"),
        ("1e-400", "0"),
        ("2", "-2"),
        ("1e2", "1e3"),
    ] {
        assert_ne!(read(one), read(other));
        assert_ne!(read(other), read(one));
    }
}

#[test]
fn a_number_is_compared_wherever_it_is_in_a_body() {
    assert_eq!(
        read(r#"{"clips": [{"frames": 34.0, "rate": 2.5e1}], "count": 1}"#),
        read(r#"{"clips": [{"frames": 34, "rate": 25}], "count": 1.0}"#)
    );
    assert_ne!(
        read(r#"{"clips": [{"frames": 9007199254740993}]}"#),
        read(r#"{"clips": [{"frames": 9007199254740992.0}]}"#)
    );
}

#[test]
fn a_number_is_not_the_string_that_spells_it() {
    assert_ne!(read("2"), read(r#""2""#));
    assert_ne!(read(r#""2.0""#), read(r#""2""#));
    assert_ne!(read("0"), read("null"));
    assert_ne!(read("0"), read("false"));
    assert_ne!(read("null"), read("false"));
    assert_eq!(read(r#""abc""#), read(r#""abc""#));
}

#[test]
fn the_order_of_members_is_no_part_of_a_body() {
    assert_eq!(
        read(r#"{"a": 1, "b": {"c": [1, 2], "d": null}}"#),
        read(r#"{"b": {"d": null, "c": [1, 2]}, "a": 1}"#)
    );
    assert_ne!(read(r#"{"a": 1}"#), read(r#"{"a": 1, "b": null}"#));
    assert_ne!(read("[1, 2]"), read("[2, 1]"));
}

#[test]
fn an_empty_object_is_not_an_empty_list() {
    assert_ne!(read("{}"), read("[]"));
    assert_eq!(read("{}"), read(" { } "));

    assert!(recorded("{}").is(&Body::Json(json!({}))));
    assert!(!recorded("{}").is(&Body::Json(json!([]))));
    assert!(!recorded("[]").is(&Body::Json(json!({}))));
}

/// The comparison of a replayed case: what was recorded is text, what was sent is the value the client holds, and the
/// value is read as the text it is sent as.
#[test]
fn a_sent_body_is_compared_with_the_recorded_one_number_by_number() {
    for (theirs, ours) in [
        (r#"{"n": 85}"#, json!({"n": 85})),
        (r#"{"n": 85.0}"#, json!({"n": 85})),
        (r#"{"n": 8.5e1}"#, json!({"n": 85})),
        (r#"{"n": 85}"#, json!({"n": 85.0})),
        (r#"{"n": 0.1}"#, json!({"n": 0.1})),
        (r#"{"n": 1.0e+25}"#, json!({"n": 1e25})),
        (r#"{"n": 18446744073709551615}"#, json!({"n": u64::MAX})),
        (r#"{"n": -9223372036854775808}"#, json!({"n": i64::MIN})),
    ] {
        assert!(
            recorded(theirs).is(&Body::Json(ours.clone())),
            "{theirs} is {ours}"
        );
    }

    for (theirs, ours) in [
        (r#"{"n": 86}"#, json!({"n": 85})),
        (r#"{"n": 85.0000000000000001}"#, json!({"n": 85})),
        (r#"{"n": 85.0000000000000001}"#, json!({"n": 85.0})),
        (
            r#"{"n": 9007199254740992.0}"#,
            json!({"n": 9_007_199_254_740_993_u64}),
        ),
        (
            r#"{"n": 9007199254740993}"#,
            json!({"n": 9_007_199_254_740_992.0}),
        ),
        (
            r#"{"n": -9007199254740992.0}"#,
            json!({"n": -9_007_199_254_740_993_i64}),
        ),
        (r#"{"n": 9223372036854775808.0}"#, json!({"n": i64::MAX})),
        (r#"{"n": 9223372036854775806}"#, json!({"n": i64::MAX})),
        (r#"{"n": 1.8446744073709552e19}"#, json!({"n": u64::MAX})),
        (
            r#"{"n": 18446744073709551615}"#,
            json!({"n": 1.844_674_407_370_955_2e19}),
        ),
    ] {
        assert!(
            !recorded(theirs).is(&Body::Json(ours.clone())),
            "{theirs} is not {ours}"
        );
    }
}

/// Nothing is written out to compare two numbers, so an exponent costs no more than its digits. One that an `i64`
/// cannot hold is refused, whatever the digits before it.
#[test]
fn a_number_whose_exponent_cannot_be_held_is_refused() {
    for text in [
        "1e9223372036854775808",
        "1e-9223372036854775809",
        "1e99999999999999999999999999999999999999",
        "10e9223372036854775807",
        "0.1e-9223372036854775808",
        "0e99999999999999999999999999999999999999",
    ] {
        let error = Json::read(text).expect_err("the exponent is more than an i64 holds");

        assert_eq!(
            error,
            format!("the exponent of {text} is more than can be compared")
        );
    }

    assert_eq!(
        body(r#"{"kind": "json", "json": {"n": [1e99999999999999999999]}}"#).err(),
        Some("the exponent of 1e99999999999999999999 is more than can be compared".to_owned())
    );
}

#[test]
fn text_that_is_not_a_json_number_is_refused() {
    for text in [
        "01",
        "-",
        "-01",
        "1.",
        ".5",
        "1.e2",
        "1e",
        "1e+",
        "1e1.5",
        "+1",
        "--1",
        "0x10",
        "1 2",
        "1,5",
        "NaN",
        "Infinity",
        "-Infinity",
        "",
    ] {
        assert!(Json::read(text).is_err(), "{text:?} was read");
    }

    assert!(Json::read("[1 2]").is_err());
    assert!(Json::read(r#"{"n": 01}"#).is_err());
}

#[test]
fn a_recorded_body_holds_what_its_kind_names_and_nothing_else() {
    assert!(body(r#"{"kind": "none"}"#).is_ok_and(|body| body.is(&Body::None)));
    assert!(
        body(r#"{"kind": "json", "json": null}"#)
            .is_ok_and(|body| body.is(&Body::Json(json!(null))))
    );
    assert!(body(r#"{"kind": "json", "json": null}"#).is_ok_and(|body| !body.is(&Body::None)));
    assert!(
        body(r#"{"kind": "multipart", "parts": []}"#)
            .is_ok_and(|body| body.is(&Body::Multipart(Vec::new())))
    );

    for text in [
        r#"{"kind": "none", "json": {}}"#,
        r#"{"kind": "none", "parts": []}"#,
        r#"{"kind": "json"}"#,
        r#"{"kind": "json", "json": {}, "parts": []}"#,
        r#"{"kind": "multipart"}"#,
        r#"{"kind": "multipart", "json": {}, "parts": []}"#,
        r#"{"kind": "json", "json": {}, "note": 1}"#,
        r#"{"kind": "form", "json": {}}"#,
        r#"{"json": {}}"#,
    ] {
        assert!(body(text).is_err(), "{text} was read");
    }
}
