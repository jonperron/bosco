import { useCallback, useEffect, useId, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import { InvalidLink, PublicShell, publicTokenFromHash } from '../public/public-page';
import { loadPublicForm, sendAnswers } from './surveys-api';
import type { Answer, FormLoad, PublicForm, SurveyProblem } from './surveys-api';

const SCALE = [1, 2, 3, 4, 5];

/** The respondent's words for a failure: a bad answer, the rate limit, or anything else. */
const answerProblem = (problem: SurveyProblem): 'invalid' | 'tooMany' | 'failed' =>
  problem === 'invalid' || problem === 'tooMany' ? problem : 'failed';

/** The questions, in the survey's language, and the send button. */
function AnswerForm({
  form,
  sending,
  problem,
  onSend,
}: {
  form: PublicForm;
  sending: boolean;
  problem: SurveyProblem | null;
  onSend: (answers: Answer[]) => void;
}) {
  const { i18n } = useTranslation();
  // The survey's language, not the browser's: the manager picked it for these people.
  const t = i18n.getFixedT(form.language);
  const headingId = useId();
  const [answers, setAnswers] = useState<Answer[]>(() => form.questions.map(() => null));
  const setAnswer = (index: number, value: Answer) =>
    setAnswers((all) => all.map((each, at) => (at === index ? value : each)));

  function submit(event: FormEvent) {
    event.preventDefault();
    onSend(answers.map((each) => (typeof each === 'string' && each.trim() === '' ? null : each)));
  }

  return (
    <form aria-labelledby={headingId} onSubmit={submit}>
      <h1 id={headingId}>{form.title}</h1>
      <p>{t('surveys.answer.anonymous')}</p>
      {form.closesOn && <p>{t('surveys.answer.closesOn', { day: form.closesOn })}</p>}
      <ol className="survey-questions">
        {form.questions.map((question, index) => (
          <li key={index}>
            {question.kind === 'text' ? (
              <label>
                {question.prompt}
                <textarea
                  maxLength={2000}
                  value={typeof answers[index] === 'string' ? answers[index] : ''}
                  onChange={(event) => setAnswer(index, event.target.value)}
                />
              </label>
            ) : (
              <fieldset>
                <legend>{question.prompt}</legend>
                {(question.kind === 'scale'
                  ? SCALE.map((value) => ({ value, label: String(value) }))
                  : (question.options ?? []).map((label, value) => ({ value, label }))
                ).map(({ value, label }) => (
                  <label key={value}>
                    <input
                      type="radio"
                      name={`question-${index}`}
                      checked={answers[index] === value}
                      onChange={() => setAnswer(index, value)}
                    />
                    {label}
                  </label>
                ))}
                {question.kind === 'scale' && <p>{t('surveys.answer.scaleHint')}</p>}
              </fieldset>
            )}
          </li>
        ))}
      </ol>
      {problem !== null && (
        <p role="alert">{t(`surveys.answer.problem.${answerProblem(problem)}`)}</p>
      )}
      <button type="submit" disabled={sending}>
        {t('surveys.answer.send')}
      </button>
    </form>
  );
}

/**
 * `/s#<token>`: the form a person got by mail. The token leaves the address bar at once and
 * only travels in POST bodies. Every 404 (unknown, used, closed) shows the same invalid link.
 */
export default function SurveyAnswerPage() {
  const { t, i18n } = useTranslation();
  // Read once: the effect below strips it from the address bar right after.
  const [token] = useState(() => publicTokenFromHash(window.location.hash));
  const [load, setLoad] = useState<FormLoad | null>(null);
  const [sending, setSending] = useState(false);
  const [sent, setSent] = useState(false);
  const [problem, setProblem] = useState<SurveyProblem | null>(null);

  useEffect(() => {
    // Out of the address bar, this tab's history entry, bookmarks and screenshots. The browser's
    // global history still keeps the URL first loaded: the token works once, and only until close.
    if (window.location.hash !== '') {
      window.history.replaceState(null, '', window.location.pathname + window.location.search);
    }
  }, []);

  const reload = useCallback(async () => {
    if (token === null) return;
    setLoad(null);
    setLoad(await loadPublicForm(token));
  }, [token]);

  useEffect(() => {
    let active = true;
    if (token !== null) {
      void loadPublicForm(token).then((loaded) => {
        if (active) setLoad(loaded);
      });
    }
    return () => {
      active = false;
    };
  }, [token]);

  async function send(answers: Answer[]) {
    if (token === null) return;
    setSending(true);
    setProblem(null);
    const outcome = await sendAnswers(token, answers);
    setSending(false);
    if (outcome.kind === 'sent') setSent(true);
    else if (outcome.kind === 'invalid') setLoad({ kind: 'invalid' });
    else setProblem(outcome.problem);
  }

  if (token === null || load?.kind === 'invalid') {
    return (
      <PublicShell>
        <InvalidLink />
      </PublicShell>
    );
  }
  const fixed = load?.kind === 'loaded' ? i18n.getFixedT(load.form.language) : t;
  return (
    <PublicShell switchable={load?.kind !== 'loaded'}>
      <section lang={load?.kind === 'loaded' ? load.form.language : undefined}>
        {load === null && <p role="status">{t('surveys.answer.loading')}</p>}
        {load?.kind === 'failed' && (
          <>
            <p role="alert">
              {t(
                load.problem === 'tooMany'
                  ? 'surveys.answer.problem.tooMany'
                  : 'surveys.answer.loadFailed',
              )}
            </p>
            <button type="button" onClick={() => void reload()}>
              {t('surveys.retry')}
            </button>
          </>
        )}
        {load?.kind === 'loaded' &&
          (sent ? (
            <>
              <h1>{fixed('surveys.answer.thanksTitle')}</h1>
              <p role="status">{fixed('surveys.answer.thanks')}</p>
            </>
          ) : (
            <AnswerForm
              form={load.form}
              sending={sending}
              problem={problem}
              onSend={(answers) => void send(answers)}
            />
          ))}
      </section>
    </PublicShell>
  );
}
