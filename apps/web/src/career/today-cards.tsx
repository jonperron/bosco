import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { personPageHash } from '../current-page';
import { initialsOf } from '../initials';
import {
  attentionCount,
  SurveyAttentionItems,
  SurveyAttentionProblem,
} from '../surveys/survey-attention';
import type { SurveyAttention } from '../surveys/survey-attention';
import { loadOneOnOneOverview } from './one-on-one-overview';
import type { OneOnOneEntry, OverviewLoad } from './one-on-one-overview';
import { useFormatDate } from './use-format-date';

/** How many 1:1s the card lists; the rest are one click away in My people. */
const SHOWN = 5;

function AlertIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      width={20}
      height={20}
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <circle cx="12" cy="12" r="9" />
      <path d="M12 8v5M12 16v.01" />
    </svg>
  );
}

/** Loading text, or the failure with a retry, while the overview is not there. */
function Pending({ load, onRetry }: { load: OverviewLoad | null; onRetry: () => void }) {
  const { t } = useTranslation();
  if (load === null) return <p role="status">{t('today.loading')}</p>;
  return (
    <>
      <p role="alert">{t('today.failed')}</p>
      <button type="button" onClick={onRetry}>
        {t('today.retry')}
      </button>
    </>
  );
}

function OneOnOneRows({ entries }: { entries: OneOnOneEntry[] }) {
  const formatDate = useFormatDate();
  return (
    <ul className="today-rows">
      {entries.slice(0, SHOWN).map(({ person, scheduledAt }) => (
        <li key={`${person.id}-${scheduledAt}`}>
          <a href={personPageHash(person.id)}>
            <span className="today-avatar" aria-hidden="true">
              {initialsOf(person.displayName)}
            </span>
            <span className="today-name">{person.displayName}</span>
            <span className="today-when">{formatDate(scheduledAt)}</span>
          </a>
        </li>
      ))}
    </ul>
  );
}

/**
 * The today view's cards from the career module's 1:1s: the next ones (or the last ones when
 * none is scheduled) and the people nobody met for a while, with the surveys still missing
 * answers when that module runs.
 */
export default function TodayCards({ surveys = [] }: { surveys?: SurveyAttention }) {
  const { t } = useTranslation();
  const [load, setLoad] = useState<OverviewLoad | null>(null);
  const meetingsHeading = useId();
  const attentionHeading = useId();

  // Only the latest load may land: a late answer of an older one is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const current = ++latestLoad.current;
    setLoad(null);
    const loaded = await loadOneOnOneOverview(new Date());
    if (current === latestLoad.current) setLoad(loaded);
  }, []);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  const overview = load?.kind === 'loaded' ? load.overview : null;
  const showUpcoming = overview === null || overview.upcoming.length > 0;
  const entries = overview === null ? [] : showUpcoming ? overview.upcoming : overview.latest;
  const source = <p className="today-source">{t('today.source')}</p>;
  const attentionTotal = (overview?.attention.length ?? 0) + attentionCount(surveys);

  return (
    <div className="app-cards">
      <section aria-labelledby={meetingsHeading}>
        <header className="card-head">
          <h2 id={meetingsHeading}>{t(showUpcoming ? 'today.upcoming' : 'today.latest')}</h2>
          <a href="#people">{t('today.allPeople')}</a>
        </header>
        {overview === null ? (
          <Pending load={load} onRetry={() => void reload()} />
        ) : (
          <>
            {entries.length > 0 ? (
              <OneOnOneRows entries={entries} />
            ) : (
              <p>{t('today.noOneOnOne')}</p>
            )}
            {source}
          </>
        )}
      </section>
      <section aria-labelledby={attentionHeading}>
        <header className="card-head">
          <h2 id={attentionHeading}>{t('today.attention.title')}</h2>
          {overview !== null && (
            <span>{t('today.attention.count', { count: attentionTotal })}</span>
          )}
        </header>
        {overview === null ? (
          <>
            <Pending load={load} onRetry={() => void reload()} />
            {/* The surveys do not wait for (or fail with) the 1:1s. */}
            {attentionCount(surveys) > 0 && (
              <ul className="today-attention">
                <SurveyAttentionItems attention={surveys} />
              </ul>
            )}
            <SurveyAttentionProblem attention={surveys} />
          </>
        ) : (
          <>
            {attentionTotal > 0 ? (
              <ul className="today-attention">
                {overview.attention.map(({ person, weeks }) => (
                  <li key={person.id} className={weeks === null ? undefined : 'today-warning'}>
                    <AlertIcon />
                    <span>
                      <strong>
                        {weeks === null
                          ? t('today.attention.never', { name: person.displayName })
                          : t('today.attention.weeks', { name: person.displayName, count: weeks })}
                      </strong>
                      <br />
                      <a href={personPageHash(person.id)}>
                        {t('today.attention.act', { name: person.displayName })}
                      </a>
                    </span>
                  </li>
                ))}
                <SurveyAttentionItems attention={surveys} />
              </ul>
            ) : (
              <p>{t('today.attention.none')}</p>
            )}
            <SurveyAttentionProblem attention={surveys} />
            {source}
          </>
        )}
      </section>
    </div>
  );
}
