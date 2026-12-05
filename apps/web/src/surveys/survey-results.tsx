import { useTranslation } from 'react-i18next';

import type { Question, QuestionResult } from './surveys-api';

/** Below this many answers, a question (and the whole survey) shows no result. */
export const RESULTS_THRESHOLD = 3;

const SCALE = [1, 2, 3, 4, 5];

function Distribution({ labels, counts }: { labels: string[]; counts: number[] }) {
  return (
    <ul className="survey-distribution">
      {labels.map((label, index) => (
        // Two options may read the same: the position is the key.
        <li key={index}>
          <span>{label}</span> <strong>{counts[index] ?? 0}</strong>
        </li>
      ))}
    </ul>
  );
}

/** One question's result: its distribution and mean, or its free texts, from 3 answers. */
function Result({ question, result }: { question: Question; result: QuestionResult }) {
  const { t, i18n } = useTranslation();
  if (result.answered < RESULTS_THRESHOLD) return <p>{t('surveys.results.tooFewForQuestion')}</p>;
  if (question.kind === 'text') {
    return result.texts.length === 0 ? (
      <p>{t('surveys.results.noText')}</p>
    ) : (
      <ul className="survey-texts">
        {result.texts.map((text, index) => (
          // The texts come shuffled and may repeat: the position is the only stable key.
          <li key={index}>{text}</li>
        ))}
      </ul>
    );
  }
  const labels = question.kind === 'scale' ? SCALE.map(String) : (question.options ?? []);
  return (
    <>
      <Distribution labels={labels} counts={result.counts} />
      {question.kind === 'scale' && result.mean !== null && result.mean !== undefined && (
        <p>
          {t('surveys.results.mean', {
            mean: new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 1 }).format(
              result.mean,
            ),
          })}
        </p>
      )}
    </>
  );
}

/** Every question's result, or why there is none yet. Counts only: never who answered. */
export default function SurveyResults({
  questions,
  results,
}: {
  questions: Question[];
  results: QuestionResult[] | null | undefined;
}) {
  const { t } = useTranslation();
  if (results === null || results === undefined) {
    return <p>{t('surveys.results.tooFew', { count: RESULTS_THRESHOLD })}</p>;
  }
  return (
    <ol className="survey-results">
      {questions.map((question, index) => {
        const result = results[index];
        return (
          <li key={index}>
            <h4>{question.prompt}</h4>
            <p className="survey-answered">
              {t('surveys.results.answered', { count: result?.answered ?? 0 })}
            </p>
            {result !== undefined && <Result question={question} result={result} />}
          </li>
        );
      })}
    </ol>
  );
}
