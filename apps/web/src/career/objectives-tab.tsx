import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import ObjectiveCard from './objective-card';
import ObjectiveForm from './objective-form';
import { createObjective, loadObjectivesView } from './objectives-api';
import type { ObjectiveFields, ObjectivesView } from './objectives-api';
import type { CareerProblem, Loaded } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';

interface ObjectivesTabProps {
  personId: string;
  name: string;
}

// shortcut: the switcher offers this year and the four before; widen it if older years matter.
const YEARS_SHOWN = 5;

/** A person's objectives for one year: progress, key results and the 1:1s they came up in. */
export default function ObjectivesTab({ personId, name }: ObjectivesTabProps) {
  const { t } = useTranslation();
  const currentYear = new Date().getFullYear();
  const [year, setYear] = useState(currentYear);
  const [view, setView] = useState<Loaded<ObjectivesView> | null>(null);
  const [adding, setAdding] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const headingId = useId();

  // Only the latest load may set the view: an older answer (another year) arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadObjectivesView(personId, year);
    if (load === latestLoad.current) setView(loaded);
  }, [personId, year]);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  const add = async (fields: ObjectiveFields): Promise<CareerProblem | null> => {
    const outcome = await createObjective(personId, year, fields);
    if (outcome === null) {
      setAdding(false);
      await reload();
      heading.current?.focus(); // the form, and the focus in it, are gone
    }
    return outcome;
  };

  const objectives = view?.kind === 'loaded' ? view.value.objectives : [];
  const doneCount = objectives.filter((objective) => objective.status === 'done').length;

  return (
    <div className="objectives" role="region" aria-labelledby={headingId}>
      <h3 id={headingId} ref={heading} tabIndex={-1}>
        {t('career.objectives.title', { name })}
      </h3>
      <label>
        {t('career.objectives.year')}
        <select
          value={year}
          onChange={(event) => {
            setView(null);
            setYear(Number(event.target.value));
          }}
        >
          {Array.from({ length: YEARS_SHOWN }, (_, index) => currentYear - index).map((value) => (
            <option key={value} value={value}>
              {value}
            </option>
          ))}
        </select>
      </label>
      <p>{t('career.objectives.note')}</p>
      <p role="status">{view === null ? t('career.objectives.loading') : ''}</p>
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
          {objectives.length === 0 ? (
            <p>{t('career.objectives.empty', { year })}</p>
          ) : (
            <>
              <p>{t('career.objectives.summary', { done: doneCount, total: objectives.length })}</p>
              {objectives.map((objective) => (
                <ObjectiveCard
                  key={objective.id}
                  objective={objective}
                  oneOnOnes={view.value.oneOnOnes}
                  onChanged={reload}
                />
              ))}
            </>
          )}
          <button type="button" aria-expanded={adding} onClick={() => setAdding(!adding)}>
            {t('career.objectives.add')}
          </button>
          {adding && (
            <ObjectiveForm objective={null} onSubmit={add} onCancel={() => setAdding(false)} />
          )}
        </>
      )}
    </div>
  );
}
