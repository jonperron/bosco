import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { createPerson, loadPeople } from './people-api';
import type { PeopleList, PersonFields, Problem } from './people-api';
import PersonForm from './person-form';
import PersonRow from './person-row';
import ProblemMessage from './problem-message';

const EMPTY_PERSON: PersonFields = { displayName: '', email: '' };

interface PeoplePanelProps {
  /** The example-notes module runs: each person offers their 1:1 notes. */
  notesEnabled?: boolean;
  /** The career module runs: each person offers their 1:1s. */
  careerEnabled?: boolean;
}

/** "My people": the people the signed-in manager manages, and the actions on them. */
export default function PeoplePanel({
  notesEnabled = false,
  careerEnabled = false,
}: PeoplePanelProps) {
  const { t } = useTranslation();
  const [list, setList] = useState<PeopleList | null>(null);
  const [notice, setNotice] = useState('');
  const heading = useRef<HTMLHeadingElement>(null);

  // Only the latest load may set the list: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadPeople();
    if (load === latestLoad.current) setList(loaded);
  }, []);

  // A superseded answer (StrictMode runs the effect twice in dev) never wins the race.
  useEffect(() => {
    let active = true;
    void loadPeople().then((loaded) => {
      if (active) setList(loaded);
    });
    return () => {
      active = false;
    };
  }, []);

  // Each change replaces the last notice: a stale "added" must not outlive the next action.
  const changed = useCallback(async () => {
    setNotice('');
    await reload();
  }, [reload]);

  // A failed write leaves the list alone, but the old notice must not stay beside its alert.
  const attempted = useCallback(() => setNotice(''), []);

  const create = async (fields: PersonFields): Promise<Problem | null> => {
    setNotice('');
    const problem = await createPerson(fields);
    if (problem === null) {
      setNotice(t('people.create.done', { name: fields.displayName }));
      await reload();
    }
    return problem;
  };

  // The row is gone with its buttons: keep keyboard focus in the panel.
  const gone = async (message: string) => {
    setNotice(message);
    heading.current?.focus();
    await reload();
  };

  return (
    <section id="people">
      <header className="card-head">
        <h2 ref={heading} tabIndex={-1}>
          {t('people.title')}
        </h2>
        {list?.kind === 'loaded' && (
          <span>{t('people.list.count', { count: list.people.length })}</span>
        )}
      </header>
      <p role="status">{list === null ? t('people.list.loading') : notice}</p>
      {list?.kind === 'failed' && (
        <>
          <ProblemMessage action="list" problem={list.problem} />
          <button
            type="button"
            onClick={() => {
              setList(null);
              heading.current?.focus(); // the button is about to unmount
              void reload();
            }}
          >
            {t('people.list.retry')}
          </button>
        </>
      )}
      {list?.kind === 'loaded' && (
        <>
          {list.people.length === 0 ? (
            <p className="list-empty">{t('people.list.empty')}</p>
          ) : (
            <ul>
              {list.people.map((person) => (
                <PersonRow
                  key={person.id}
                  person={person}
                  careerEnabled={careerEnabled}
                  onAttempt={attempted}
                  onChanged={changed}
                  onGone={gone}
                  notesEnabled={notesEnabled}
                />
              ))}
            </ul>
          )}
          <h3>{t('people.create.title')}</h3>
          <PersonForm
            action="create"
            label={t('people.create.title')}
            initial={EMPTY_PERSON}
            onSubmit={create}
          />
        </>
      )}
    </section>
  );
}
