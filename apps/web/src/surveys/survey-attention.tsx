import { useEffect, useId, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { loadSurveys } from './surveys-api';
import type { Survey } from './surveys-api';

/** The open surveys someone has not answered yet; null while loading, 'failed' on error. */
export type SurveyAttention = Survey[] | 'failed' | null;

/** Loads the surveys "Needs your attention" lists, only while the module runs. */
export function useSurveyAttention(enabled: boolean): SurveyAttention {
  const [attention, setAttention] = useState<SurveyAttention>(null);
  useEffect(() => {
    if (!enabled) return;
    let active = true;
    setAttention(null);
    void loadSurveys().then((loaded) => {
      if (!active) return;
      setAttention(
        loaded.kind === 'failed'
          ? 'failed'
          : loaded.surveys.filter((survey) => survey.state === 'open' && survey.counts.missing > 0),
      );
    });
    return () => {
      active = false;
    };
  }, [enabled]);
  return attention;
}

/** How many items the surveys add to "Needs your attention". */
export const attentionCount = (attention: SurveyAttention): number =>
  Array.isArray(attention) ? attention.length : 0;

/** The surveys' rows of "Needs your attention", inside its list. */
export function SurveyAttentionItems({ attention }: { attention: SurveyAttention }) {
  const { t } = useTranslation();
  if (!Array.isArray(attention)) return null;
  return attention.map((survey) => (
    <li key={survey.id} className="today-warning">
      <span>
        <strong>
          {t('surveys.attention.missing', { title: survey.title, count: survey.counts.missing })}
        </strong>
        <br />
        <a href="#surveys">{t('surveys.attention.act', { title: survey.title })}</a>
      </span>
    </li>
  ));
}

/** Says the surveys could not be read, under "Needs your attention". */
export function SurveyAttentionProblem({ attention }: { attention: SurveyAttention }) {
  const { t } = useTranslation();
  return attention === 'failed' ? <p role="alert">{t('surveys.attention.failed')}</p> : null;
}

/** "Needs your attention" on its own, when the career module (and its 1:1 card) is off. */
export function SurveyAttentionCard({ attention }: { attention: SurveyAttention }) {
  const { t } = useTranslation();
  const headingId = useId();
  const count = attentionCount(attention);
  return (
    <section aria-labelledby={headingId}>
      <header className="card-head">
        <h2 id={headingId}>{t('today.attention.title')}</h2>
        {Array.isArray(attention) && <span>{t('today.attention.count', { count })}</span>}
      </header>
      {attention === null && <p role="status">{t('surveys.attention.loading')}</p>}
      {count > 0 && (
        <ul className="today-attention">
          <SurveyAttentionItems attention={attention} />
        </ul>
      )}
      {Array.isArray(attention) && count === 0 && <p>{t('today.attention.none')}</p>}
      <SurveyAttentionProblem attention={attention} />
    </section>
  );
}
