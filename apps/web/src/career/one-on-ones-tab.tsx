import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import OneOnOneEditor from './one-on-one-editor';
import { loadOneOnOnes, startOneOnOne } from './one-on-ones-api';
import type { CareerProblem, Loaded, OneOnOneSummary } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import { useFormatDate } from './use-format-date';

interface OneOnOnesTabProps {
  personId: string;
  name: string;
}

function startOfToday(): number {
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  return today.getTime();
}

/** The current 1:1: the latest one you can still change, scheduled today or later. */
function currentOf(summaries: OneOnOneSummary[]): OneOnOneSummary | undefined {
  const from = startOfToday();
  return summaries.find(
    (summary) => !summary.readOnly && new Date(summary.scheduledAt).getTime() >= from,
  );
}

/** A person's 1:1s: the current one to work on, "Start 1:1" when none, and the past ones. */
export default function OneOnOnesTab({ personId, name }: OneOnOnesTabProps) {
  const { t } = useTranslation();
  const formatDate = useFormatDate();
  const [list, setList] = useState<Loaded<OneOnOneSummary[]> | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const [startProblem, setStartProblem] = useState<CareerProblem | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const headingId = useId();
  const pastHeading = useId();

  // Only the latest load may set the list: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadOneOnOnes(personId);
    if (load === latestLoad.current) setList(loaded);
  }, [personId]);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  const start = async () => {
    setStarting(true);
    setStartProblem(null);
    const started = await startOneOnOne(personId, new Date().toISOString());
    setStarting(false);
    if (started.kind === 'failed') setStartProblem(started.problem);
    await reload();
    if (started.kind === 'loaded') heading.current?.focus(); // the button is gone with it
  };

  const summaries = list?.kind === 'loaded' ? list.value : [];
  const current = currentOf(summaries);
  const past = summaries.filter((summary) => summary !== current);

  return (
    <div className="one-on-ones" role="region" aria-labelledby={headingId}>
      <h3 id={headingId} ref={heading} tabIndex={-1}>
        {t('career.title', { name })}
      </h3>
      <p role="status">{list === null ? t('career.list.loading') : ''}</p>
      {list?.kind === 'failed' && (
        <>
          <CareerProblemMessage problem={list.problem} />
          <button
            type="button"
            onClick={() => {
              setList(null);
              heading.current?.focus(); // the button is about to unmount
              void reload();
            }}
          >
            {t('career.retry')}
          </button>
        </>
      )}
      {list?.kind === 'loaded' && (
        <>
          {current === undefined ? (
            <>
              <p>{t('career.list.noCurrent')}</p>
              <button type="button" disabled={starting} onClick={() => void start()}>
                {t('career.start')}
              </button>
              {startProblem !== null && <CareerProblemMessage problem={startProblem} />}
            </>
          ) : (
            <OneOnOneEditor key={current.id} id={current.id} readOnly={false} />
          )}
          <h4 id={pastHeading}>{t('career.past.title')}</h4>
          {past.length === 0 ? (
            <p>{t('career.past.empty')}</p>
          ) : (
            <ul aria-labelledby={pastHeading}>
              {past.map((summary) => (
                <li key={summary.id}>
                  <button
                    type="button"
                    aria-expanded={summary.id === openId}
                    onClick={() => setOpenId(summary.id === openId ? null : summary.id)}
                  >
                    {t('career.past.item', {
                      date: formatDate(summary.scheduledAt),
                      count: summary.actionItemCount,
                    })}
                    {summary.archivedAt !== null && ` · ${t('career.past.archived')}`}
                  </button>
                  {summary.id === openId && <OneOnOneEditor id={summary.id} readOnly />}
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </div>
  );
}
