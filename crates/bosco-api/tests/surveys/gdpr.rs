//! The GDPR hooks through the core routes (export section, person and manager erasure) and the
//! retention purge of closed surveys.

use axum::http::{Method, StatusCode};
use bosco_contract::Module;
use bosco_module_surveys::SURVEYS;
use serde_json::json;
use time::{Duration, OffsetDateTime};

use crate::fixture::{call, with_fixture};

async fn count(pool: &sqlx::PgPool, table: &str) -> i64 {
    let query = match table {
        "survey" => "select count(*) from module_surveys.survey",
        "recipient" => "select count(*) from module_surveys.recipient",
        "answer" => "select count(*) from module_surveys.answer",
        _ => panic!("no table {table}"),
    };
    sqlx::query_scalar(query).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn gdpr_export_lists_the_surveys_sent_never_whether_answered_nor_the_answers() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        f.answer(
            &f.last_mail_to("Kim").token(),
            json!([4, 1, "secret words"]),
        )
        .await;
        let uri = format!("/api/people/{kim}/export");
        let (status, exported) = call(&f.app, Method::GET, &uri, &f.author, None).await;
        assert_eq!(status, StatusCode::OK, "export: {exported}");
        let surveys = &exported["modules"]["surveys"]["surveys"];
        assert_eq!(
            (
                surveys.as_array().map(Vec::len),
                &surveys[0]["surveyId"],
                &surveys[0]["title"],
                surveys[0]["sentAt"].is_string()
            ),
            (Some(1), &json!(id), &json!("Q4 team health"), true),
            "the survey sent"
        );
        let mut fields: Vec<&String> = surveys[0].as_object().unwrap().keys().collect();
        fields.sort();
        assert_eq!(
            fields,
            ["sentAt", "surveyId", "title"],
            "nothing says whether Kim answered"
        );
        assert!(
            !exported.to_string().contains("secret words"),
            "never the answers"
        );
    })
    .await;
}

#[tokio::test]
async fn gdpr_erase_person_drops_their_rows_keeps_anonymous_answers_and_a_manager_their_surveys() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let id = f.draft(&f.author, &[&kim, &sam, &lee]).await;
        f.act(&f.author, &id, "open").await;
        f.run_jobs().await;
        f.answer(&f.last_mail_to("Kim").token(), json!([4, 1, ""]))
            .await;
        f.draft(&f.other, &[]).await;

        let (status, body) = call(
            &f.app,
            Method::DELETE,
            &format!("/api/people/{kim}"),
            &f.author,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "Kim erased: {body}");
        let mut left: Vec<String> =
            sqlx::query_scalar("select person_id::text from module_surveys.recipient")
                .fetch_all(&f.pool)
                .await
                .unwrap();
        left.sort();
        let mut expected = vec![sam.clone(), lee.clone()];
        expected.sort();
        assert_eq!(left, expected, "Sam's and Lee's rows only");
        assert_eq!(
            count(&f.pool, "answer").await,
            1,
            "the anonymous answer stays"
        );

        // A manager who still manages someone cannot be erased: Sam and Lee go to other first.
        for person in [&sam, &lee] {
            let handover = format!("/api/people/{person}/handover");
            let to = Some(json!({"toManagerEmail": "other@example.test"}));
            let (status, _) = call(&f.app, Method::POST, &handover, &f.author, to).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{person} handed over");
        }
        let me = format!("/api/people/{}", f.author_id);
        let (status, body) = call(&f.app, Method::DELETE, &me, &f.author, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "author erased: {body}");
        assert_eq!(count(&f.pool, "survey").await, 1, "other's draft only");
        assert_eq!(
            count(&f.pool, "answer").await,
            0,
            "the author's answers went"
        );
        assert_eq!(count(&f.pool, "recipient").await, 0, "and the recipients");
    })
    .await;
}

#[tokio::test]
async fn purge_deletes_closed_surveys_older_than_the_retention_only() {
    with_fixture(|f| async move {
        let [kim, sam, lee] = f.three(&f.author).await;
        let people = [kim.as_str(), &sam, &lee];
        let old = f.draft(&f.author, &people).await;
        let by_day = f.draft(&f.author, &people).await;
        let recent = f.draft(&f.author, &people).await;
        let open = f.draft(&f.author, &people).await;
        for id in [&old, &by_day, &recent, &open] {
            let (status, body) = f.act(&f.author, id, "open").await;
            assert_eq!(status, StatusCode::OK, "opened: {body}");
        }
        f.act(&f.author, &old, "close").await;
        f.act(&f.author, &recent, "close").await;
        sqlx::query(
            "update module_surveys.survey set closed_at = now() - interval '40 days' \
             where id = $1::uuid",
        )
        .bind(&old)
        .execute(&f.pool)
        .await
        .unwrap();
        sqlx::query(
            "update module_surveys.survey set closes_on = current_date - 40 where id = $1::uuid",
        )
        .bind(&by_day)
        .execute(&f.pool)
        .await
        .unwrap();
        let cutoff = OffsetDateTime::now_utc() - Duration::days(30);
        let deleted = SURVEYS.purge(cutoff, &f.module).await.unwrap();
        assert_eq!(deleted, 2, "closed by hand and by day, 40 days ago");
        let left: Vec<String> =
            sqlx::query_scalar("select id::text from module_surveys.survey order by id")
                .fetch_all(&f.pool)
                .await
                .unwrap();
        let mut expected = vec![recent, open];
        expected.sort();
        assert_eq!(left, expected, "recent closed and open stay");
    })
    .await;
}
