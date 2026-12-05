//! Aggregated results, only once enough answers exist that none points to a person.

use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::model::{Question, QuestionKind};

/// Fewer answers than this show no result at all.
pub const MIN_ANSWERS: usize = 5;

/// One question's result.
#[derive(Debug, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct QuestionResult {
    /// How many answered this question.
    answered: usize,
    /// Scale: answers per value 1 to 5; choice: per option; text: empty.
    counts: Vec<usize>,
    /// Scale only: the mean of the given values.
    mean: Option<f64>,
    /// Text only: the non-empty answers, in random order. Counts, mean and texts stay empty
    /// for a question fewer than 5 people answered.
    texts: Vec<String>,
}

/// The results of `answers` (each one value per question, in random order), or `None` below
/// [`MIN_ANSWERS`].
pub fn results(questions: &[Question], answers: &[Value]) -> Option<Vec<QuestionResult>> {
    if answers.len() < MIN_ANSWERS {
        return None;
    }
    Some(
        questions
            .iter()
            .enumerate()
            .map(|(index, question)| {
                let given: Vec<&Value> = answers
                    .iter()
                    .filter_map(|answer| answer.get(index))
                    .filter(|value| !value.is_null())
                    .collect();
                one(question, &given)
            })
            .collect(),
    )
}

fn slot_of(counts: &mut [usize], index: u64) -> Option<&mut usize> {
    counts.get_mut(usize::try_from(index).ok()?)
}

fn one(question: &Question, given: &[&Value]) -> QuestionResult {
    // A question most people left out would show one person's answer: the threshold holds per
    // question too.
    if given.len() < MIN_ANSWERS {
        return QuestionResult {
            answered: given.len(),
            counts: Vec::new(),
            mean: None,
            texts: Vec::new(),
        };
    }
    let slots = match question.kind {
        QuestionKind::Scale => 5,
        QuestionKind::Choice => question.options.len(),
        QuestionKind::Text => 0,
    };
    let mut counts = vec![0; slots];
    let mut texts = Vec::new();
    let mut sum = 0u64;
    for value in given {
        match (question.kind, value) {
            (QuestionKind::Text, Value::String(text)) if !text.trim().is_empty() => {
                texts.push(text.clone());
            }
            (QuestionKind::Scale, value) => {
                let score = value.as_u64().filter(|v| (1..=5).contains(v));
                if let Some((slot, score)) =
                    score.and_then(|v| Some((slot_of(&mut counts, v - 1)?, v)))
                {
                    *slot += 1;
                    sum += score;
                }
            }
            (QuestionKind::Choice, value) => {
                if let Some(slot) = value.as_u64().and_then(|v| slot_of(&mut counts, v)) {
                    *slot += 1;
                }
            }
            _ => {}
        }
    }
    let scored: usize = counts.iter().sum();
    let mean = (question.kind == QuestionKind::Scale && scored > 0)
        .then(|| (sum as f64 / scored as f64 * 100.0).round() / 100.0);
    QuestionResult {
        answered: given.len(),
        counts,
        mean,
        texts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn questions() -> Vec<Question> {
        serde_json::from_value(json!([
            {"kind": "scale", "prompt": "Pace?"},
            {"kind": "choice", "prompt": "Day?", "options": ["Mon", "Fri"]},
            {"kind": "text", "prompt": "Else?"},
        ]))
        .unwrap()
    }

    #[test]
    fn four_answers_show_nothing_five_show_the_aggregates() {
        let four = [
            json!([1, 0, "a"]),
            json!([2, 1, "b"]),
            json!([3, 1, "c"]),
            json!([4, 1, "d"]),
        ];
        assert_eq!(results(&questions(), &four), None, "below the threshold");
        let five = [
            json!([1, 0, "a"]),
            json!([4, 1, " "]),
            json!([4, 1, null]),
            json!([2, 0, "b"]),
            json!([4, 1, null]),
        ];
        let shown = results(&questions(), &five).unwrap();
        assert_eq!(shown[0].counts, vec![1, 1, 0, 3, 0], "scale counts");
        assert_eq!(shown[0].mean, Some(3.0), "scale mean");
        assert_eq!(shown[1].counts, vec![2, 3], "choice counts");
        assert_eq!(shown[1].mean, None, "no mean for a choice");
        assert_eq!(
            (shown[2].answered, &shown[2].texts),
            (3, &Vec::<String>::new()),
            "a question three people answered shows nothing"
        );
        let texts = [
            json!([1, 0, "a"]),
            json!([2, 1, " "]),
            json!([3, 1, "b"]),
            json!([3, 1, "c"]),
            json!([3, 1, "d"]),
            json!([3, 1, "e"]),
        ];
        let shown = results(&questions(), &texts).unwrap();
        assert_eq!(shown[2].texts.len(), 5, "blank texts left out");
    }
}
