//! Contract section 6: the kinds of error, and when a response is a declared refusal.

use std::error::Error as _;

use serde::Deserialize;
use serde_json::json;
use splicewire_connector::{Error, Method, Refusal, Request, Response};

use super::recorded;

#[derive(Debug, Deserialize, PartialEq)]
struct PlanLimit {
    code: String,
    limit: i64,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Conflict {
    holder: String,
}

/// A component that decodes from any object, so only the required members decide whether a body is its refusal.
#[derive(Debug, Deserialize, PartialEq)]
struct Soft {
    code: Option<String>,
    limit: Option<i64>,
}

/// A request that declares a 402 refusal and a 409 refusal.
fn guarded() -> Request {
    let mut request = Request::new(Method::Post, "/api/v1/media/1/augment");
    request
        .refusal(Refusal::of::<PlanLimit>(402, &["code", "limit"]))
        .refusal(Refusal::of::<Conflict>(409, &["holder"]));

    request
}

async fn error_for(request: Request, response: Response) -> Error {
    let (client, recorder) = recorded();
    recorder.answer(response);

    client
        .send(request)
        .await
        .expect_err("the response is outside 200 to 299")
}

#[tokio::test]
async fn a_response_outside_200_to_299_is_an_api_error_with_the_response() {
    let response = Response::new(
        404,
        vec![("x-request-id".to_owned(), "r-1".to_owned())],
        r#"{"message":"Not found."}"#,
    );

    let error = error_for(
        Request::new(Method::Get, "/api/v1/tags/9"),
        response.clone(),
    )
    .await;

    assert!(
        matches!(&error, Error::Api(carried) if carried == &response),
        "{error:?}"
    );
    assert_eq!(error.status(), Some(404));
    assert_eq!(
        error.response().and_then(|r| r.header("X-Request-Id")),
        Some("r-1")
    );
    assert_eq!(error.refusal::<PlanLimit>(), None);
    assert_eq!(error.to_string(), "the API answered 404");
}

/// What an error prints: as a caller logs it, and as `unwrap` and `expect` print it.
fn printed(error: &Error) -> String {
    format!("{error}\n{error:?}\n{error:#?}")
}

#[tokio::test]
async fn an_api_error_prints_its_status_and_nothing_of_the_response() {
    let response = Response::new(
        500,
        vec![("set-cookie".to_owned(), "session=made-up-secret".to_owned())],
        r#"{"message":"made-up-secret"}"#,
    );

    let error = error_for(Request::new(Method::Get, "/api/v1/tags"), response.clone()).await;

    assert_eq!(error.to_string(), "the API answered 500");
    assert_eq!(format!("{error:?}"), "Api { status: 500 }");
    assert!(!printed(&error).contains("made-up-secret"), "{error:#?}");
    assert!(error.source().is_none());

    // The response is still the caller's to read, and to print when they choose to.
    assert_eq!(error.response(), Some(&response));
    assert!(format!("{:?}", error.response()).contains("made-up-secret"));
}

#[tokio::test]
async fn a_refusal_prints_its_status_and_nothing_of_the_response() {
    let response = Response::with_json(402, &json!({"code": "made-up-secret", "limit": 3}));

    let error = error_for(guarded(), response.clone()).await;

    assert_eq!(error.to_string(), "the request was refused (402)");
    assert_eq!(format!("{error:?}"), "Refusal { status: 402, .. }");
    assert!(!printed(&error).contains("made-up-secret"), "{error:#?}");
    assert!(error.source().is_none());

    let Error::Refusal(refused) = &error else {
        panic!("expected a refusal, got {error:?}");
    };

    assert_eq!(format!("{refused:?}"), "Refused { status: 402, .. }");
    assert!(!format!("{refused:#?}").contains("made-up-secret"));

    // The response and the decoded refusal are still the caller's to read.
    assert_eq!(refused.response, response);
    assert_eq!(
        error
            .refusal::<PlanLimit>()
            .map(|limit| limit.code.as_str()),
        Some("made-up-secret")
    );
}

#[tokio::test]
async fn a_redirect_or_a_server_error_is_an_api_error_too() {
    for status in [301, 304, 500, 503] {
        let error = error_for(guarded(), Response::new(status, Vec::new(), "")).await;

        assert!(matches!(error, Error::Api(_)), "{status}: {error:?}");
    }
}

#[tokio::test]
async fn a_declared_refusal_decodes_to_its_component() {
    let response = Response::with_json(402, &json!({"code": "plan_limit", "limit": 3, "more": 1}));

    let error = error_for(guarded(), response.clone()).await;

    assert!(matches!(error, Error::Refusal(_)), "{error:?}");
    assert_eq!(
        error.refusal::<PlanLimit>(),
        Some(&PlanLimit {
            code: "plan_limit".to_owned(),
            limit: 3
        })
    );
    assert_eq!(error.refusal::<Conflict>(), None);
    assert_eq!(error.status(), Some(402));
    assert_eq!(error.response(), Some(&response));
    assert_eq!(error.to_string(), "the request was refused (402)");
}

#[tokio::test]
async fn each_declared_status_has_its_own_refusal() {
    let error = error_for(
        guarded(),
        Response::with_json(409, &json!({"holder": "u1"})),
    )
    .await;

    assert_eq!(
        error.refusal::<Conflict>(),
        Some(&Conflict {
            holder: "u1".to_owned()
        })
    );
    assert_eq!(error.refusal::<PlanLimit>(), None);
}

#[tokio::test]
async fn a_required_member_that_is_null_still_counts_as_held() {
    let mut request = Request::new(Method::Post, "/api/v1/x");
    request.refusal(Refusal::of::<Soft>(422, &["code"]));

    let error = error_for(request, Response::with_json(422, &json!({"code": null}))).await;

    assert_eq!(
        error.refusal::<Soft>(),
        Some(&Soft {
            code: None,
            limit: None
        })
    );
}

#[tokio::test]
async fn a_body_without_every_required_member_is_an_api_error() {
    let mut request = Request::new(Method::Post, "/api/v1/x");
    request.refusal(Refusal::of::<Soft>(402, &["code", "limit"]));

    let response = Response::with_json(402, &json!({"code": "plan_limit"}));
    assert!(serde_json::from_slice::<Soft>(&response.body).is_ok());

    let error = error_for(request, response).await;

    assert!(matches!(error, Error::Api(_)), "{error:?}");
    assert_eq!(error.status(), Some(402));
}

#[tokio::test]
async fn a_body_that_does_not_decode_to_the_component_is_an_api_error() {
    let response = Response::with_json(402, &json!({"code": "plan_limit", "limit": "three"}));

    let error = error_for(guarded(), response).await;

    assert!(matches!(error, Error::Api(_)), "{error:?}");
}

#[tokio::test]
async fn a_body_that_is_not_a_json_object_is_an_api_error() {
    for body in ["", "<html>", "[1,2]", "\"refused\""] {
        let error = error_for(guarded(), Response::new(402, Vec::new(), body)).await;

        assert!(matches!(error, Error::Api(_)), "{body:?}: {error:?}");
    }
}

#[tokio::test]
async fn an_undeclared_status_is_an_api_error_whatever_the_body_holds() {
    let response = Response::with_json(403, &json!({"code": "plan_limit", "limit": 3}));

    let error = error_for(guarded(), response).await;

    assert!(matches!(error, Error::Api(_)), "{error:?}");
}

#[tokio::test]
async fn a_request_that_did_not_complete_is_a_transport_error_with_its_cause() {
    let (client, recorder) = recorded();
    recorder.fail("connection reset by peer");

    let error = client
        .send(guarded())
        .await
        .expect_err("the transport failed");

    assert!(matches!(error, Error::Transport(_)), "{error:?}");
    assert_eq!(
        error.source().map(ToString::to_string).as_deref(),
        Some("connection reset by peer")
    );
    assert_eq!(error.to_string(), "the request did not complete");
    assert_eq!(error.status(), None);
    assert!(error.response().is_none());
}

#[tokio::test]
async fn a_transport_error_says_nothing_its_cause_says() {
    let cause = "no route to https://api.example.test/?key=made-up-secret";
    let (client, recorder) = recorded();
    recorder.fail(cause);

    let error = client
        .send(guarded())
        .await
        .expect_err("the transport failed");

    // The text is the runtime's alone, as a caller logs it and as `unwrap` and `expect` print it.
    assert_eq!(error.to_string(), "the request did not complete");
    assert_eq!(format!("{error:?}"), "Transport(..)");
    assert_eq!(format!("{error:#?}"), "Transport(..)");

    // The cause is still there for a caller who asks for it.
    assert_eq!(
        error.source().map(ToString::to_string).as_deref(),
        Some(cause)
    );
}

#[tokio::test]
async fn the_recorder_answers_in_order_then_with_an_empty_object() {
    let (client, recorder) = recorded();
    recorder
        .answer(Response::with_json(201, &json!({"data": {"id": 1}})))
        .fail("down");

    let first = client
        .send(Request::new(Method::Post, "/api/v1/a"))
        .await
        .unwrap();
    let second = client.send(Request::new(Method::Post, "/api/v1/b")).await;
    let third = client
        .send(Request::new(Method::Post, "/api/v1/c"))
        .await
        .unwrap();

    assert_eq!(first.status, 201);
    assert!(matches!(second, Err(Error::Transport(_))));
    assert_eq!(
        (third.status, third.text().into_owned()),
        (200, "{}".to_owned())
    );
    assert_eq!(recorder.requests().len(), 3);
}

#[test]
fn a_configuration_error_says_what_is_wrong() {
    let error = Error::config("the path argument and the body disagree");

    assert!(matches!(error, Error::Config(_)));
    assert_eq!(
        error.to_string(),
        "the client is set up wrongly: the path argument and the body disagree"
    );
    assert_eq!(error.status(), None);
}

#[tokio::test]
async fn a_refusal_gathers_its_required_members_one_at_a_time() {
    let mut refusal = Refusal::of::<Soft>(402, &[]);
    refusal.requires("code").requires("limit");

    assert_eq!(refusal.required(), ["code", "limit"]);

    let mut request = Request::new(Method::Post, "/api/v1/x");
    request.refusal(refusal.clone());

    let held = Response::with_json(402, &json!({"code": "plan_limit", "limit": null}));
    let error = error_for(request, held).await;

    assert!(matches!(error, Error::Refusal(_)), "{error:?}");

    let mut request = Request::new(Method::Post, "/api/v1/x");
    request.refusal(refusal);

    let lacking = Response::with_json(402, &json!({"code": "plan_limit"}));
    let error = error_for(request, lacking).await;

    assert!(matches!(error, Error::Api(_)), "{error:?}");
}

#[test]
fn a_refusal_can_be_read_back() {
    let refusal = Refusal::of::<PlanLimit>(402, &["code", "limit"]);

    assert_eq!(refusal.status(), 402);
    assert_eq!(refusal.required(), ["code", "limit"]);
    assert!(format!("{refusal:?}").contains("PlanLimit"));
}
