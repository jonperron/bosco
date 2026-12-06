import { useId } from 'react';
import { useTranslation } from 'react-i18next';
import type { TFunction } from 'i18next';

import SurveyResults, { RESULTS_THRESHOLD } from './survey-results';
import type { Survey } from './surveys-api';

/** How long the API holds a survey's next reminder after one went out. */
const REMINDER_GAP_MS = 24 * 60 * 60 * 1000;

interface SurveyDetailProps {
  survey: Survey;
  busy: boolean;
  onEdit: () => void;
  onOpen: () => void;
  onClose: () => void;
  onRemind: () => void;
  onDelete: () => void;
}

/** Why "Send a reminder" is off, or null when it is on. */
function reminderNote(survey: Survey, t: TFunction, locale: string): string | null {
  if (survey.canRemind) return null;
  if (survey.remindedAt !== null && survey.remindedAt !== undefined) {
    const next = new Date(new Date(survey.remindedAt).getTime() + REMINDER_GAP_MS);
    return t('surveys.detail.nextReminder', {
      when: new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }).format(
        next,
      ),
    });
  }
  return null;
}

/** One survey: its counts, its results once closed with 5 answers, and what its state allows. */
export default function SurveyDetail({
  survey,
  busy,
  onEdit,
  onOpen,
  onClose,
  onRemind,
  onDelete,
}: SurveyDetailProps) {
  const { t, i18n } = useTranslation();
  const headingId = useId();
  const reminderId = useId();
  const { counts } = survey;
  const note = survey.state === 'open' ? reminderNote(survey, t, i18n.language) : null;

  return (
    <article className="survey-detail" aria-labelledby={headingId}>
      <h3 id={headingId}>{survey.title}</h3>
      <p>
        {t(`surveys.state.${survey.state}`)} · {t(`surveys.language.${survey.language}`)}
        {survey.closesOn && <> · {t('surveys.detail.closesOn', { day: survey.closesOn })}</>}
      </p>
      {survey.state === 'draft' ? (
        <>
          <p>{t('surveys.detail.recipients', { count: counts.recipients })}</p>
          <p>{t('surveys.detail.openHint')}</p>
          <div className="survey-actions">
            <button type="button" onClick={onEdit} disabled={busy}>
              {t('surveys.detail.edit')}
            </button>
            <button type="button" onClick={onOpen} disabled={busy}>
              {t('surveys.detail.open')}
            </button>
            <button type="button" onClick={onDelete} disabled={busy}>
              {t('surveys.detail.delete')}
            </button>
          </div>
        </>
      ) : (
        <>
          <dl className="survey-counts">
            <div>
              <dt>{t('surveys.counts.sent')}</dt>
              <dd>{counts.sent}</dd>
            </div>
            <div>
              <dt>{t('surveys.counts.answered')}</dt>
              <dd>{counts.answered}</dd>
            </div>
            <div>
              <dt>{t('surveys.counts.missing')}</dt>
              <dd>{counts.missing}</dd>
            </div>
          </dl>
          <div className="survey-actions">
            {survey.state === 'open' && (
              <>
                <button
                  type="button"
                  onClick={onRemind}
                  disabled={busy || !survey.canRemind}
                  aria-describedby={reminderId}
                >
                  {t('surveys.detail.remind')}
                </button>
                <button type="button" onClick={onClose} disabled={busy}>
                  {t('surveys.detail.close')}
                </button>
              </>
            )}
            <button type="button" onClick={onDelete} disabled={busy}>
              {t('surveys.detail.delete')}
            </button>
          </div>
          {survey.state === 'open' && (
            <p id={reminderId}>{note ?? t('surveys.detail.reminderLimit')}</p>
          )}
          {survey.state === 'open' ? (
            <p>{t('surveys.results.afterClose', { count: RESULTS_THRESHOLD })}</p>
          ) : (
            <>
              <h4>{t('surveys.results.title')}</h4>
              <SurveyResults questions={survey.questions} results={survey.results} />
            </>
          )}
        </>
      )}
    </article>
  );
}
