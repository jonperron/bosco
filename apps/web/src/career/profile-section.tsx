import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { Loaded } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import { loadProfileView } from './profile-api';
import type { ProfileView } from './profile-api';
import { useFormatDay } from './use-format-date';

interface ProfileSectionProps {
  personId: string;
  name: string;
  /** Opens the training plan tab, where the path is edited. */
  onOpenTraining: () => void;
  /** Opens the objectives tab, where the objectives behind the history and the count live. */
  onOpenObjectives: () => void;
}

/** The career section of a person's profile: their path, what happened, and the data kept. */
export default function ProfileSection({
  personId,
  name,
  onOpenTraining,
  onOpenObjectives,
}: ProfileSectionProps) {
  const { t } = useTranslation();
  const [view, setView] = useState<Loaded<ProfileView> | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const headingId = useId();

  // Only the latest load may set the view: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadProfileView(personId);
    if (load === latestLoad.current) setView(loaded);
  }, [personId]);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  return (
    <div className="career-profile" role="region" aria-labelledby={headingId}>
      <h3 id={headingId} ref={heading} tabIndex={-1}>
        {t('career.profile.title', { name })}
      </h3>
      <p role="status">{view === null ? t('career.profile.loading') : ''}</p>
      {view?.kind === 'failed' && (
        <>
          <CareerProblemMessage problem={view.problem} />
          <button
            type="button"
            onClick={() => {
              setView(null);
              heading.current?.focus(); // the button is about to unmount
              void reload();
            }}
          >
            {t('career.retry')}
          </button>
        </>
      )}
      {view?.kind === 'loaded' && (
        <>
          <PathPart view={view.value} name={name} onOpenTraining={onOpenTraining} />
          <HistoryPart view={view.value} onOpenObjectives={onOpenObjectives} />
          <CountsPart view={view.value} />
        </>
      )}
    </div>
  );
}

interface PathPartProps {
  view: ProfileView;
  name: string;
  onOpenTraining: () => void;
}

/** The levels of the path, the current and goal ones marked; edited on the training plan. */
function PathPart({ view, name, onOpenTraining }: PathPartProps) {
  const { t } = useTranslation();
  const formatDay = useFormatDay();
  const headingId = useId();
  const { placement, path } = view;
  return (
    <section aria-labelledby={headingId}>
      <h4 id={headingId}>{t('career.profile.path')}</h4>
      {placement === null || path === null ? (
        <p>{t('career.placement.none', { name })}</p>
      ) : (
        <>
          <p>{path.name}</p>
          <ol>
            {path.levels.map((level) => (
              <li key={level.id}>
                {level.name}
                {level.id === placement.currentLevelId && ` · ${t('career.profile.current')}`}
                {level.id === placement.targetLevelId && ` · ${t('career.profile.goal')}`}
              </li>
            ))}
          </ol>
          {placement.targetDate !== null && (
            <p>{t('career.profile.goalBy', { date: formatDay(placement.targetDate) })}</p>
          )}
        </>
      )}
      <button type="button" onClick={onOpenTraining}>
        {t('career.profile.openTraining')}
      </button>
    </section>
  );
}

/** What the module recorded about the person, newest first. */
function HistoryPart({
  view,
  onOpenObjectives,
}: {
  view: ProfileView;
  onOpenObjectives: () => void;
}) {
  const { t } = useTranslation();
  const formatDay = useFormatDay();
  const headingId = useId();
  const { history } = view.profile;
  return (
    <section aria-labelledby={headingId}>
      <h4 id={headingId}>{t('career.profile.history')}</h4>
      {history.length === 0 ? (
        <p>{t('career.profile.noHistory')}</p>
      ) : (
        <ul>
          {history.map((line, index) => (
            <li key={index}>
              {t('career.profile.objectiveDone', {
                date: formatDay(line.on),
                title: line.title,
                year: line.year,
              })}
            </li>
          ))}
        </ul>
      )}
      <button type="button" onClick={onOpenObjectives}>
        {t('career.profile.openObjectives')}
      </button>
    </section>
  );
}

/** How many records the module keeps; the person's export and erase cover all of them. */
function CountsPart({ view }: { view: ProfileView }) {
  const { t } = useTranslation();
  const headingId = useId();
  const { counts } = view.profile;
  return (
    <section aria-labelledby={headingId}>
      <h4 id={headingId}>{t('career.profile.data')}</h4>
      <dl>
        <dt>{t('career.profile.oneOnOnes')}</dt>
        <dd>{counts.oneOnOnes}</dd>
        <dt>{t('career.profile.objectives')}</dt>
        <dd>{counts.objectives}</dd>
        <dt>{t('career.profile.trainingItems')}</dt>
        <dd>{counts.trainingItems}</dd>
      </dl>
      <p>{t('career.profile.dataNote')}</p>
    </section>
  );
}
