//! The rights rows: every manager route for the author, another manager and no session; a
//! recipient the author does not manage; and the public routes' token rows, which all answer
//! the same 404.

use axum::http::{Method, StatusCode};
use bosco_contract::PublicToken;
use serde_json::{Value, json};

use crate::fixture::{ANSWERS_PATH, FORM_PATH, SURVEYS_PATH, call, questions, with_fixture};

#[tokio::test]
async fn only_the_author_reaches_a_survey() {
    with_fixture(|f| async move {
        let kim = f.person(&f.author, "Kim").await;
        let id = f.draft(&f.author, &[&kim]).await;
        let one = format!("{SURVEYS_PATH}/{id}");
        let body = json!({"title": "t", "language": "en", "questions": questions(),
            "personIds": []});
        let routes: [(Method, String, Option<Value>); 7] = [
            (Method::GET, one.clone(), None),
            (Method::PUT, one.clone(), Some(body)),
            (Method::POST, format!("{one}/open"), None),
            (Method::POST, format!("{one}/close"), None),
            (Method::POST, format!("{one}/reminders"), None),
            (Method::GET, SURVEYS_PATH.to_owned(), None),
            (Method::DELETE, one.clone(), None),
        ];
        for (method, uri, body) in &routes {
            let row = format!("{method} {uri}");
            let (anonymous, _) = call(&f.app, method.clone(), uri, "", body.clone()).await;
            assert_eq!(anonymous, StatusCode::UNAUTHORIZED, "anonymous: {row}");
            let (status, answer) = call(&f.app, method.clone(), uri, &f.other, body.clone()).await;
            if uri == SURVEYS_PATH {
                assert_eq!(answer, json!([]), "other lists none of the author's: {row}");
            } else {
                assert_eq!(
                    (status, &answer["code"]),
                    (StatusCode::NOT_FOUND, &json!("survey_not_found")),
                    "other manager: {row}"
                );
            }
        }
        let (status, _) = f.read(&f.author, &id).await;
        assert_eq!(status, StatusCode::OK, "the author still reads it");
        let (status, _) = call(&f.app, Method::DELETE, &one, &f.author, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "the author deletes it");
    })
    .await;
}

#[tokio::test]
async fn recipients_must_be_people_the_author_manages() {
    with_fixture(|f| async move {
        let theirs = f.person(&f.other, "Noor").await;
        let body = json!({"title": "t", "language": "en", "questions": questions(),
            "personIds": [theirs]});
        let (status, answer) =
            call(&f.app, Method::POST, SURVEYS_PATH, &f.author, Some(body)).await;
        assert_eq!(
            (status, &answer["code"]),
            (StatusCode::NOT_FOUND, &json!("person_not_managed")),
            "another manager's person"
        );
        let broken = json!({"title": "", "language": "en", "questions": [], "personIds": []});
        let (status, answer) =
            call(&f.app, Method::POST, SURVEYS_PATH, &f.author, Some(broken)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "rules: {answer}");
        assert_eq!(
            answer["message"].as_array().map(Vec::len),
            Some(2),
            "{answer}"
        );
    })
    .await;
}

#[tokio::test]
async fn unknown_malformed_used_and_closed_tokens_get_the_same_404() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        let used = f.last_mail_to("Kim").token();
        f.answer(&used, json!([1, 0, ""])).await;
        let closed = f.last_mail_to("Sam").token();
        f.act(&f.author, &id, "close").await;
        let unknown = PublicToken::generate().unwrap().link;

        let (_, reference) = f.form(&unknown).await;
        let rows: [(&str, Value); 6] = [
            ("unknown", json!({"token": unknown})),
            ("malformed", json!({"token": "short"})),
            ("used", json!({"token": used})),
            ("closed", json!({"token": closed})),
            ("no token", json!({})),
            ("not a string", json!({"token": 42})),
        ];
        for (row, body) in rows {
            for path in [FORM_PATH, ANSWERS_PATH] {
                let mut body = body.clone();
                if path == ANSWERS_PATH {
                    body["answers"] = json!([1, 0, ""]);
                }
                let (status, answer) = call(&f.app, Method::POST, path, "", Some(body)).await;
                assert_eq!(
                    (status, &answer),
                    (StatusCode::NOT_FOUND, &reference),
                    "{row} on {path}"
                );
            }
        }
        // A manager's session changes nothing on the public routes.
        let (status, _) = call(
            &f.app,
            Method::POST,
            FORM_PATH,
            &f.author,
            Some(json!({"token": used})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "a session does not help");
    })
    .await;
}
