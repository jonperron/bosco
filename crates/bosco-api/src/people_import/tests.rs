use axum::http::HeaderValue;

use super::*;

#[test]
fn parses_uuids_as_nest_parse_uuid_pipe() {
    let id = "6F9619FF-8B86-D011-B42D-00C04FC964FF";
    assert_eq!(
        parse_uuid(id).map(|uuid| uuid.to_string()),
        Some(id.to_ascii_lowercase())
    );
    for refused in [
        "",
        "not-a-uuid",
        "6f9619ff8b86d011b42d00c04fc964ff",
        "{6f9619ff-8b86-d011-b42d-00c04fc964ff}",
    ] {
        assert_eq!(parse_uuid(refused), None, "{refused}");
    }
}

#[test]
fn validates_the_handover_body_with_class_validator_messages() {
    let valid = json!({ "toManagerEmail": "  Alex.Doe@example.test " });
    assert_eq!(
        handover_email(Some(&valid)).unwrap().as_str(),
        "Alex.Doe@example.test"
    );
    let all = vec![
        "toManagerEmail must be shorter than or equal to 320 characters".to_owned(),
        "toManagerEmail must be ASCII".to_owned(),
        "toManagerEmail must be an email".to_owned(),
    ];
    assert_eq!(handover_email(None).unwrap_err(), all, "no body");
    assert_eq!(
        handover_email(Some(&json!({ "toManagerEmail": 1 }))).unwrap_err(),
        all
    );
    assert_eq!(
        handover_email(Some(&json!({ "toManagerEmail": "nope" }))).unwrap_err(),
        ["toManagerEmail must be an email"],
    );
    assert_eq!(
        handover_email(Some(
            &json!({ "toManagerEmail": "a@example.test", "role": "x" })
        ))
        .unwrap_err(),
        ["property role should not exist"],
        "unknown properties are refused, never dropped",
    );
}

async fn read(
    headers: &[(&'static str, &str)],
    body: &'static str,
    limit: usize,
) -> Result<Option<Bytes>, StatusCode> {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        map.insert(*name, HeaderValue::from_str(value).unwrap());
    }
    read_body(&map, Body::from(body), "text/csv", limit)
        .await
        .map_err(|response| response.status())
}

#[tokio::test]
async fn reads_csv_bodies_as_body_parser() {
    let csv = [
        ("content-type", "Text/CSV; charset=UTF-8"),
        ("content-length", "3"),
    ];
    assert_eq!(read(&csv, "a,b", 10).await, Ok(Some(Bytes::from("a,b"))));
    let json = [
        ("content-type", "application/json"),
        ("content-length", "2"),
    ];
    assert_eq!(
        read(&json, "{}", 10).await,
        Ok(None),
        "another type is left unparsed"
    );
    assert_eq!(
        read(&[("content-type", "text/csv")], "", 10).await,
        Ok(None),
        "no body"
    );
    let large = [("content-type", "text/csv"), ("content-length", "11")];
    assert_eq!(
        read(&large, "", 10).await,
        Err(StatusCode::PAYLOAD_TOO_LARGE),
        "declared size"
    );
    let chunked = [
        ("content-type", "text/csv"),
        ("transfer-encoding", "chunked"),
    ];
    assert_eq!(
        read(&chunked, "0123456789x", 10).await,
        Err(StatusCode::PAYLOAD_TOO_LARGE)
    );
    let latin = [
        ("content-type", "text/csv; charset=latin1"),
        ("content-length", "1"),
    ];
    assert_eq!(
        read(&latin, "a", 10).await,
        Err(StatusCode::UNSUPPORTED_MEDIA_TYPE)
    );
    let gzip = [
        ("content-type", "text/csv"),
        ("content-encoding", "gzip"),
        ("content-length", "1"),
    ];
    assert_eq!(
        read(&gzip, "a", 10).await,
        Err(StatusCode::UNSUPPORTED_MEDIA_TYPE)
    );
}

#[tokio::test]
async fn answers_nest_bodies_for_people_errors() {
    use axum::body::to_bytes;
    let busy = people_error(PeopleError::ImportTimeout);
    assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(busy.headers()[RETRY_AFTER], "5");
    let body: Value =
        serde_json::from_slice(&to_bytes(busy.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(body["code"], "people_import_timeout");
    let cycle = people_error(PeopleError::ManagerCycle);
    assert_eq!(cycle.status(), StatusCode::CONFLICT);
    let body: Value =
        serde_json::from_slice(&to_bytes(cycle.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(
        body,
        json!({
            "message": "The new manager reports to this person, directly or not.",
            "error": "Conflict",
            "statusCode": 409,
        })
    );
}
