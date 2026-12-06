//! A survey's life: draft, open (the links go out by mail), answers through the public routes,
//! live counts, and results once closed with 5 answers, reminders, closing.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::fixture::{PUBLIC_URL, SURVEYS_PATH, call, questions, with_fixture};

#[tokio::test]
async fn a_survey_goes_from_draft_to_mailed_links_answers_and_results() {
    with_fixture(|f| async move {
        let kim = f.person(&f.author, "Kim").await;
        let sam = f.person(&f.author, "Sam").await;
        let lee = f.person(&f.author, "Lee").await;
        let ana = f.person(&f.author, "Ana").await;
        let bob = f.person(&f.author, "Bob").await;
        let id = f.draft(&f.author, &[&kim, &sam]).await;

        // A draft can change, recipients included.
        let body = json!({"title": "Q4 health", "language": "en", "questions": questions(),
            "closesOn": "2999-12-31", "personIds": [kim, sam, lee, ana, bob, kim]});
        let uri = format!("{SURVEYS_PATH}/{id}");
        let (status, draft) = call(&f.app, Method::PUT, &uri, &f.author, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "replaced: {draft}");
        assert_eq!(
            (&draft["state"], &draft["title"], &draft["counts"]),
            (
                &json!("draft"),
                &json!("Q4 health"),
                &json!({"recipients": 5, "sent": 0, "answered": 0, "missing": 5})
            ),
            "draft with each person once"
        );
        assert!(f.sent().is_empty(), "nothing mailed for a draft");

        let (status, opened) = f.act(&f.author, &id, "open").await;
        assert_eq!(status, StatusCode::OK, "opened: {opened}");
        assert_eq!(opened["state"], json!("open"), "open");
        f.run_jobs().await;
        let mails = f.sent();
        assert_eq!(mails.len(), 5, "one mail per recipient");
        let kim_mail = f.last_mail_to("Kim");
        assert!(
            kim_mail.data.contains("Survey: Q4 health"),
            "subject: {}",
            kim_mail.data
        );
        assert!(
            kim_mail.data.contains(&format!("{PUBLIC_URL}/s#")),
            "the link uses the install's address (not the request's Origin) and a fragment"
        );
        let (_, read) = f.read(&f.author, &id).await;
        assert_eq!(read["counts"]["sent"], json!(5), "all sent");
        // Jobs are idempotent: running them again mails nobody twice.
        f.run_jobs().await;
        assert_eq!(f.sent().len(), 5, "no second mail");

        // Questions are frozen once open.
        let (status, _) = call(&f.app, Method::PUT, &uri, &f.author, Some(body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "frozen");

        let (status, form) = f.form(&kim_mail.token()).await;
        assert_eq!(status, StatusCode::OK, "form: {form}");
        assert_eq!(
            (
                &form["title"],
                &form["language"],
                &form["questions"],
                &form["closesOn"]
            ),
            (
                &json!("Q4 health"),
                &json!("en"),
                &questions(),
                &json!("2999-12-31")
            ),
            "the form"
        );
        let answers = [
            ("Kim", json!([5, 0, "More demos"])),
            ("Sam", json!([3, 1, ""])),
            ("Lee", json!([4, 1, null])),
            ("Ana", json!([2, 0, "Fewer meetings"])),
        ];
        for (name, given) in answers {
            let (status, body) = f.answer(&f.last_mail_to(name).token(), given).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{name} answered: {body}");
        }
        let (_, read) = f.read(&f.author, &id).await;
        assert_eq!(
            (&read["counts"], &read["results"]),
            (
                &json!({"recipients": 5, "sent": 5, "answered": 4, "missing": 1}),
                &Value::Null
            ),
            "four answers: counts only, no results"
        );
        let (status, _) = f
            .answer(&f.last_mail_to("Bob").token(), json!([1, 1, null]))
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Bob answered");
        let (_, read) = f.read(&f.author, &id).await;
        assert_eq!(
            (&read["counts"], &read["results"]),
            (
                &json!({"recipients": 5, "sent": 5, "answered": 5, "missing": 0}),
                &Value::Null
            ),
            "five answers on an open survey: live counts only, no results"
        );
        // Nothing says who answered, not even in storage: an answer row has no recipient and
        // no time.
        let columns: Vec<String> = sqlx::query_scalar(
            "select column_name::text from information_schema.columns \
             where table_schema = 'module_surveys' and table_name = 'answer' order by 1",
        )
        .fetch_all(&f.pool)
        .await
        .unwrap();
        assert_eq!(columns, ["answers", "id", "survey_id"], "answer columns");

        let (status, closed) = f.act(&f.author, &id, "close").await;
        assert_eq!(
            (status, &closed["state"]),
            (StatusCode::OK, &json!("closed")),
            "closed"
        );
        assert_eq!(
            closed["results"],
            json!([
                {"answered": 5, "counts": [1, 1, 1, 1, 1], "mean": 3.0, "texts": []},
                {"answered": 5, "counts": [2, 3], "mean": null, "texts": []},
                {"answered": 2, "counts": [], "mean": null, "texts": []},
            ]),
            "closed with five answers: the aggregates, but not of a question two people \
             answered (a blank text is no answer)"
        );
        let (status, _) = f.act(&f.author, &id, "close").await;
        assert_eq!(status, StatusCode::CONFLICT, "closed once");
    })
    .await;
}

#[tokio::test]
async fn an_answer_is_final_and_a_wrong_one_spends_nothing() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        let token = f.last_mail_to("Kim").token();

        let (status, body) = f.answer(&token, json!([9, 0, "x"])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "out of scale: {body}");
        let (status, body) = f.answer(&token, json!([1, 0, "a\u{0}b"])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "NUL in a text: {body}");
        let (status, _) = f.answer(&token, json!([1])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "one per question");
        let (status, _) = f.form(&token).await;
        assert_eq!(status, StatusCode::OK, "still usable after a refusal");

        let (first, second) = tokio::join!(
            f.answer(&token, json!([1, 0, "a"])),
            f.answer(&token, json!([2, 1, "b"])),
        );
        let mut statuses = [first.0, second.0];
        statuses.sort();
        assert_eq!(
            statuses,
            [StatusCode::NO_CONTENT, StatusCode::NOT_FOUND],
            "two concurrent answers: one wins"
        );
        let stored: i64 = sqlx::query_scalar("select count(*) from module_surveys.answer")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(stored, 1, "one answer stored");
        let (status, _) = f.form(&token).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "used: the form is gone");
    })
    .await;
}

/// A mail's body from its greeting on, the link's token blanked: what tells two mails apart.
fn body_without_token(mail: &crate::fixture::Received) -> String {
    let start = mail.data.find("Your manager asks").expect("a body");
    mail.data[start..].replace(&mail.token(), "<token>")
}

/// How many mail audit rows each recipient has, as the manager sees it in their export.
async fn mail_rows(f: &crate::fixture::Fixture) -> Vec<i64> {
    sqlx::query_scalar(
        "select count(*) from core.audit_log where action = 'mail' \
         group by subject_person_id order by 1",
    )
    .fetch_all(&f.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn reminders_go_to_everyone_alike_at_most_once_a_day_and_spend_no_used_link() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        let (status, _) = f.act(&f.author, &id, "reminders").await;
        assert_eq!(status, StatusCode::CONFLICT, "a draft gets no reminder");
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        for name in ["Kim", "Lee"] {
            f.answer(&f.last_mail_to(name).token(), json!([1, 0, ""]))
                .await;
        }
        let first_sam = f.last_mail_to("Sam").token();
        let (_, read) = f.read(&f.author, &id).await;
        assert_eq!(read["canRemind"], json!(true), "a reminder may go");

        let (status, reminded) = f.act(&f.author, &id, "reminders").await;
        assert_eq!(status, StatusCode::OK, "reminded: {reminded}");
        assert_eq!(reminded["canRemind"], json!(false), "not again today");
        f.run_jobs().await;
        f.run_jobs().await;
        assert_eq!(
            f.sent().len(),
            6,
            "one reminder each, answered or not, once"
        );
        assert_eq!(
            mail_rows(&f).await,
            [2, 2, 2],
            "the audit says nothing of who answered"
        );
        let (kim_reminder, sam_reminder) = (f.last_mail_to("Kim"), f.last_mail_to("Sam"));
        assert!(sam_reminder.data.contains("Reminder: "), "reminder subject");
        assert!(
            kim_reminder.data.contains("Reminder: "),
            "same subject when answered"
        );
        assert_eq!(
            body_without_token(&kim_reminder),
            body_without_token(&sam_reminder),
            "the same mail, answered or not"
        );
        let (status, _) = f.form(&kim_reminder.token()).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "an answered person's reminder link 404s"
        );
        let (status, _) = f.answer(&kim_reminder.token(), json!([2, 1, ""])).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "and takes no second answer");
        let (status, _) = f.form(&first_sam).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "the older link stops");
        let (status, _) = f.form(&sam_reminder.token()).await;
        assert_eq!(status, StatusCode::OK, "the newest link works");

        let uri = format!("{SURVEYS_PATH}/{id}/reminders");
        let response = {
            use axum::body::Body;
            use axum::extract::Request;
            use tower::ServiceExt;
            let request = Request::builder()
                .method(Method::POST)
                .uri(&uri)
                .header("origin", crate::fixture::ORIGIN)
                .header("cookie", format!("__Host-bosco_session={}", f.author))
                .body(Body::empty())
                .unwrap();
            f.app.clone().oneshot(request).await.unwrap()
        };
        assert_eq!(
            response.status(),
            StatusCode::TOO_MANY_REQUESTS,
            "24 h apart"
        );
        let wait: i64 = response.headers()["retry-after"]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!(wait > 86_000 && wait <= 86_400, "Retry-After {wait}");

        sqlx::query("update module_surveys.survey set reminded_at = now() - interval '25 hours'")
            .execute(&f.pool)
            .await
            .unwrap();
        let (status, _) = f.act(&f.author, &id, "reminders").await;
        assert_eq!(status, StatusCode::OK, "a day later");
        f.answer(&f.last_mail_to("Sam").token(), json!([null, null, null]))
            .await;
        f.run_jobs().await;
        assert_eq!(
            f.sent().len(),
            9,
            "Sam answered before the job ran: mailed all the same"
        );
        let (status, _) = f.form(&f.last_mail_to("Sam").token()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "Sam's answer stays final");
        sqlx::query("update module_surveys.survey set reminded_at = now() - interval '25 hours'")
            .execute(&f.pool)
            .await
            .unwrap();
        let (status, body) = f.act(&f.author, &id, "reminders").await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::CONFLICT, &json!("nobody_to_remind")),
            "everyone answered"
        );
        let (status, closed) = f.act(&f.author, &id, "close").await;
        assert_eq!(
            (status, &closed["results"]),
            (StatusCode::OK, &Value::Null),
            "closed with three answers: still no results"
        );
    })
    .await;
}

#[tokio::test]
async fn a_survey_asks_at_most_100_people() {
    with_fixture(|f| async move {
        // The cap is checked before who is managed: unknown ids show where it falls.
        let ids = |count: usize| -> Vec<String> {
            (0..count)
                .map(|_| uuid::Uuid::new_v4().to_string())
                .collect()
        };
        let body = |people: Vec<String>| {
            Some(
                json!({"title": "Big", "language": "en", "questions": questions(),
                "personIds": people}),
            )
        };
        let (status, refused) = call(
            &f.app,
            Method::POST,
            SURVEYS_PATH,
            &f.author,
            body(ids(101)),
        )
        .await;
        assert_eq!(
            (status, &refused["code"]),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                &json!("too_many_recipients")
            ),
            "101 refused: {refused}"
        );
        let (status, under) = call(
            &f.app,
            Method::POST,
            SURVEYS_PATH,
            &f.author,
            body(ids(100)),
        )
        .await;
        assert_eq!(
            (status, &under["code"]),
            (StatusCode::NOT_FOUND, &json!("person_not_managed")),
            "100 pass the cap: {under}"
        );
        let mut repeated = ids(100);
        repeated.push(repeated[0].clone());
        let (status, _) = call(
            &f.app,
            Method::POST,
            SURVEYS_PATH,
            &f.author,
            body(repeated),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "a repeat is one person");
        let (status, _) = call(
            &f.app,
            Method::POST,
            SURVEYS_PATH,
            &f.author,
            body(ids(501)),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "past 500 ids the body itself is refused"
        );

        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        let uri = format!("{SURVEYS_PATH}/{id}");
        let (status, refused) = call(&f.app, Method::PUT, &uri, &f.author, body(ids(101))).await;
        assert_eq!(
            (status, &refused["code"]),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                &json!("too_many_recipients")
            ),
            "a draft cannot grow past 100 either"
        );
    })
    .await;
}

#[tokio::test]
async fn opening_needs_three_recipients_still_managed_and_a_future_closing_day() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        for people in [&[][..], &[kim.as_str(), &sam][..]] {
            let id = f.draft(&f.author, people).await;
            let (status, body) = f.act(&f.author, &id, "open").await;
            assert_eq!(
                (status, &body["code"]),
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    &json!("too_few_recipients")
                ),
                "{} recipients refused",
                people.len()
            );
        }
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        let (status, body) = f.act(&f.author, &id, "open").await;
        assert_eq!(status, StatusCode::OK, "3 recipients accepted: {body}");

        let past = json!({"title": "Late", "language": "fr", "questions": questions(),
            "closesOn": "2000-01-01", "personIds": [kim]});
        let (_, late) = call(&f.app, Method::POST, SURVEYS_PATH, &f.author, Some(past)).await;
        let late = late["id"].as_str().unwrap();
        let (status, body) = f.act(&f.author, late, "open").await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::BAD_REQUEST, &json!("closes_on_past")),
            "closing day passed"
        );

        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        let handover = format!("/api/people/{kim}/handover");
        let to = Some(json!({"toManagerEmail": "other@example.test"}));
        let (status, _) = call(&f.app, Method::POST, &handover, &f.author, to).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Kim handed over");
        let (status, body) = f.act(&f.author, &id, "open").await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::NOT_FOUND, &json!("person_not_managed")),
            "a recipient handed over before the opening"
        );
    })
    .await;
}

#[tokio::test]
async fn a_handed_over_persons_link_works_until_the_survey_closes() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        let token = f.last_mail_to("Kim").token();
        let handover = format!("/api/people/{kim}/handover");
        let to = Some(json!({"toManagerEmail": "other@example.test"}));
        let (status, body) = call(&f.app, Method::POST, &handover, &f.author, to).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Kim handed over: {body}");
        let (status, _) = f.form(&token).await;
        assert_eq!(status, StatusCode::OK, "still works after the handover");

        // The closing day passing closes it, with no write.
        sqlx::query("update module_surveys.survey set closes_on = current_date - 1")
            .execute(&f.pool)
            .await
            .unwrap();
        let (status, _) = f.form(&token).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "closed by its day");
        let (_, read) = f.read(&f.author, &id).await;
        assert_eq!(read["state"], json!("closed"), "shown closed");
    })
    .await;
}

#[tokio::test]
async fn a_reminder_that_overtakes_the_first_mail_is_worded_as_the_first_mail() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        f.act(&f.author, &id, "open").await;
        // The first mails have not gone yet (a send job still retrying).
        sqlx::query("delete from bosco_jobs.job where queue = 'bosco-module.surveys'")
            .execute(&f.pool)
            .await
            .unwrap();
        let (status, body) = f.act(&f.author, &id, "reminders").await;
        assert_eq!(status, StatusCode::OK, "reminded: {body}");
        f.run_jobs().await;
        let mails = f.sent();
        assert_eq!(mails.len(), 3, "one mail each");
        assert!(
            mails.iter().all(|mail| mail.data.contains("Survey: ")),
            "worded as the first mail"
        );
        let (status, _) = f.form(&f.last_mail_to("Kim").token()).await;
        assert_eq!(status, StatusCode::OK, "the link works");
    })
    .await;
}

#[tokio::test]
async fn an_answer_or_a_deletion_behind_a_held_survey_row_answers_503_not_a_hang() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        let token = f.last_mail_to("Kim").token();
        // A mail job or a manager write holding the survey row.
        let mut holder = f.pool.begin().await.unwrap();
        sqlx::query("select 1 from module_surveys.survey where id = $1::uuid for update")
            .bind(&id)
            .execute(&mut *holder)
            .await
            .unwrap();
        let (status, body) = f.answer(&token, json!([1, 0, "a"])).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::SERVICE_UNAVAILABLE, &json!("survey_busy")),
            "answer bounded"
        );
        let uri = format!("{SURVEYS_PATH}/{id}");
        let (status, body) = call(&f.app, Method::DELETE, &uri, &f.author, None).await;
        assert_eq!(
            (status, &body["code"]),
            (StatusCode::SERVICE_UNAVAILABLE, &json!("survey_busy")),
            "deletion bounded"
        );
        holder.rollback().await.unwrap();
        let (status, _) = f.answer(&token, json!([1, 0, "a"])).await;
        assert_eq!(
            status,
            StatusCode::NO_CONTENT,
            "answered once the row is free"
        );
    })
    .await;
}

#[tokio::test]
async fn results_show_once_the_closing_day_passes() {
    with_fixture(|f| async move {
        let mut people = Vec::new();
        for name in ["Kim", "Sam", "Lee", "Ana", "Bob"] {
            people.push(f.person(&f.author, name).await);
        }
        let ids: Vec<&str> = people.iter().map(String::as_str).collect();
        let id = f.draft(&f.author, &ids).await;
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        for name in ["Kim", "Sam", "Lee", "Ana", "Bob"] {
            let (status, _) = f
                .answer(&f.last_mail_to(name).token(), json!([2, 0, ""]))
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{name} answered");
        }
        let (status, read) = f.read(&f.author, &id).await;
        assert_eq!(status, StatusCode::OK, "open read: {read}");
        assert_eq!(
            (&read["state"], &read["results"]),
            (&json!("open"), &Value::Null),
            "open: no results"
        );
        sqlx::query(
            "update module_surveys.survey set closes_on = (now() at time zone 'UTC')::date - 1",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let (_, read) = f.read(&f.author, &id).await;
        assert_eq!(
            (&read["state"], &read["results"][0]["mean"]),
            (&json!("closed"), &json!(2.0)),
            "closed by its day: the results show"
        );
    })
    .await;
}

#[tokio::test]
async fn a_read_of_a_closed_survey_waits_for_an_answer_still_in_flight() {
    with_fixture(|f| async move {
        let mut people = Vec::new();
        for name in ["Kim", "Sam", "Lee", "Ana", "Bob"] {
            people.push(f.person(&f.author, name).await);
        }
        let ids: Vec<&str> = people.iter().map(String::as_str).collect();
        let id = f.draft(&f.author, &ids).await;
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        for name in ["Kim", "Sam", "Lee", "Ana"] {
            let (status, _) = f
                .answer(&f.last_mail_to(name).token(), json!([2, 0, ""]))
                .await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{name} answered");
        }
        sqlx::query(
            "update module_surveys.survey set closes_on = (now() at time zone 'UTC')::date - 1",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        // The fifth answer passed the closing-day check just before midnight: it holds the
        // survey row share-locked and has not committed.
        let mut in_flight = f.pool.begin().await.unwrap();
        sqlx::query("select 1 from module_surveys.survey where id = $1::uuid for share")
            .bind(&id)
            .execute(&mut *in_flight)
            .await
            .unwrap();
        sqlx::query(
            "insert into module_surveys.answer (id, survey_id, answers) \
             values (gen_random_uuid(), $1::uuid, '[2,0,\"\"]'::jsonb)",
        )
        .bind(&id)
        .execute(&mut *in_flight)
        .await
        .unwrap();
        let (app, author, uri) = (
            f.app.clone(),
            f.author.clone(),
            format!("{SURVEYS_PATH}/{id}"),
        );
        let read = tokio::spawn(async move { call(&app, Method::GET, &uri, &author, None).await });
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(
            !read.is_finished(),
            "the read waits: it cannot show 4 answers then 5"
        );
        in_flight.commit().await.unwrap();
        let (status, body) = read.await.unwrap();
        assert_eq!(status, StatusCode::OK, "read: {body}");
        assert_eq!(
            body["results"][0]["mean"],
            json!(2.0),
            "5 answers: results show"
        );
    })
    .await;
}
