//! Contract section 9: a file of the corpus is for one version of the contract and one domain, and holds cases or
//! names the methods that have none, each as `{method, reason, detail}` with a reason of the closed list.

use super::replay::Corpus;

const DOMAIN: &str = "Clips";

/// A method without a case, as `splicewire/laravel-beam` writes one.
const ENTRY: &str =
    r#"{"method": "showFrame", "reason": "pathArgumentType", "detail": "frame is a number"}"#;

/// A file of the corpus with no case, whose `uncased` list is the text given.
fn file(uncased: &str) -> String {
    format!(r#"{{"contract": 1, "domain": "{DOMAIN}", "cases": [], "uncased": {uncased}}}"#)
}

/// What is wrong with a file, or `None` when it is read.
fn fault(text: &str) -> Option<String> {
    Corpus::parse(text, DOMAIN).err()
}

/// A file that is refused as no file of the corpus, with what serde said of it.
#[track_caller]
fn refused(text: &str) -> String {
    let fault = fault(text).unwrap_or_else(|| panic!("{text} was read as a file of the corpus"));

    fault
        .strip_prefix("is not a file of the corpus: ")
        .unwrap_or_else(|| panic!("{text} was refused as something else: {fault}"))
        .to_owned()
}

#[test]
fn a_file_with_no_case_is_read_when_it_names_a_method_without_one() {
    assert_eq!(fault(&file(&format!("[{ENTRY}]"))), None);
}

#[test]
fn every_reason_of_the_closed_list_is_read() {
    for reason in [
        "pathArgumentType",
        "pathValueReserved",
        "typeHasNoValue",
        "requiredCycle",
        "emptyRecord",
    ] {
        let entry = format!(r#"{{"method": "showFrame", "reason": "{reason}", "detail": "why"}}"#);

        assert_eq!(fault(&file(&format!("[{entry}]"))), None, "{reason}");
    }
}

#[test]
fn an_entry_that_is_null_names_no_method() {
    assert!(refused(&file("[null]")).starts_with("invalid type: null"));
    assert!(refused(&file(&format!("[{ENTRY}, null]"))).starts_with("invalid type: null"));
}

#[test]
fn an_entry_that_is_not_an_object_is_refused() {
    for entry in [r#""showFrame""#, "7", "true"] {
        let said = refused(&file(&format!("[{entry}]")));

        assert!(said.starts_with("invalid type: "), "{entry}: {said}");
    }
}

/// serde reads a struct from a list of its members in order as well as from an object. An entry is the object.
#[test]
fn an_entry_written_as_a_list_of_the_three_is_refused() {
    for entry in [
        r#"["showFrame", "pathArgumentType", "frame is a number"]"#,
        "[]",
    ] {
        let said = refused(&file(&format!("[{entry}]")));

        assert!(
            said.starts_with("invalid type: sequence"),
            "{entry}: {said}"
        );
    }
}

#[test]
fn an_entry_missing_one_of_the_three_is_refused() {
    for (missing, entry) in [
        (
            "method",
            r#"{"reason": "pathArgumentType", "detail": "frame is a number"}"#,
        ),
        (
            "reason",
            r#"{"method": "showFrame", "detail": "frame is a number"}"#,
        ),
        (
            "detail",
            r#"{"method": "showFrame", "reason": "pathArgumentType"}"#,
        ),
        ("method", "{}"),
    ] {
        let said = refused(&file(&format!("[{entry}]")));

        assert!(
            said.starts_with(&format!("missing field `{missing}`")),
            "{entry}: {said}"
        );
    }
}

#[test]
fn an_entry_with_a_member_the_contract_does_not_name_is_refused() {
    let entry = r#"{"method": "showFrame", "reason": "pathArgumentType", "detail": "frame is a number", "note": "x"}"#;
    let said = refused(&file(&format!("[{entry}]")));

    assert!(said.starts_with("unknown field `note`"), "{said}");
}

#[test]
fn a_reason_outside_the_closed_list_is_refused() {
    for reason in ["tooHard", "PathArgumentType", "path_argument_type", ""] {
        let entry = format!(r#"{{"method": "showFrame", "reason": "{reason}", "detail": "why"}}"#);
        let said = refused(&file(&format!("[{entry}]")));

        assert!(
            said.starts_with(&format!("unknown variant `{reason}`")),
            "{reason}: {said}"
        );
    }
}

#[test]
fn a_member_of_an_entry_that_is_not_a_string_is_refused() {
    for entry in [
        r#"{"method": 7, "reason": "pathArgumentType", "detail": "frame is a number"}"#,
        r#"{"method": "showFrame", "reason": null, "detail": "frame is a number"}"#,
        r#"{"method": "showFrame", "reason": "pathArgumentType", "detail": null}"#,
        r#"{"method": "showFrame", "reason": "pathArgumentType", "detail": ["frame is a number"]}"#,
    ] {
        refused(&file(&format!("[{entry}]")));
    }
}

/// A file with no case stands on the methods it names. An entry with the three members and nothing in its method
/// names none, and one with nothing in its detail does not say why.
#[test]
fn an_entry_whose_method_or_detail_says_nothing_is_refused() {
    for (member, said, nothing) in [
        ("method", "the member `method` names no method", ""),
        ("method", "the member `method` names no method", r" \t"),
        ("detail", "the member `detail` says nothing", ""),
        ("detail", "the member `detail` says nothing", "  "),
    ] {
        let entry = ENTRY.replace(
            match member {
                "method" => r#""method": "showFrame""#,
                _ => r#""detail": "frame is a number""#,
            },
            &format!(r#""{member}": "{nothing}""#),
        );

        assert_ne!(entry, ENTRY);

        for entries in [format!("[{entry}]"), format!("[{ENTRY}, {entry}]")] {
            let refusal = refused(&file(&entries));

            assert!(refusal.starts_with(said), "{entries}: {refusal}");
        }
    }
}

#[test]
fn a_file_with_no_case_and_no_method_without_one_proves_nothing() {
    assert_eq!(
        fault(&file("[]")).as_deref(),
        Some("has no case and names no method without one, so it proves nothing"),
    );
}

#[test]
fn a_file_without_its_list_of_methods_without_a_case_is_refused() {
    let text = format!(r#"{{"contract": 1, "domain": "{DOMAIN}", "cases": []}}"#);

    assert!(refused(&text).starts_with("missing field `uncased`"));
    assert!(refused(&file("null")).starts_with("invalid type: null"));
    assert!(refused(&file("{}")).starts_with("invalid type: map"));
}

#[test]
fn a_file_for_another_version_of_the_contract_is_refused() {
    let text = file(&format!("[{ENTRY}]")).replace(r#""contract": 1"#, r#""contract": 2"#);

    assert_eq!(
        fault(&text).as_deref(),
        Some("is written for another version of the contract: 2, where this replay reads 1"),
    );
}

#[test]
fn a_file_of_another_domain_is_refused() {
    let text = file(&format!("[{ENTRY}]"));

    assert_eq!(
        Corpus::parse(&text, "Tracks").err().as_deref(),
        Some("holds the cases of another domain: Clips"),
    );
}

#[test]
fn a_file_with_a_member_the_contract_does_not_name_is_refused() {
    let text = file(&format!("[{ENTRY}]")).replace(r#""cases": []"#, r#""cases": [], "note": "x""#);

    assert!(refused(&text).starts_with("unknown field `note`"));
}
