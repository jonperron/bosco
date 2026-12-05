import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { personPageHash } from '../current-page';
import { initialsOf } from '../initials';
import { createPerson, loadPeople } from './people-api';
import type { PeopleList, PersonFields, Problem } from './people-api';
import PersonForm from './person-form';
import ProblemMessage from './problem-message';

const EMPTY_PERSON: PersonFields = { displayName: '', email: '' };

/** "My people": the people the signed-in manager manages, each a link to their own page. */
export default function PeoplePanel() {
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

  const create = async (fields: PersonFields): Promise<Problem | null> => {
    setNotice('');
    const problem = await createPerson(fields);
    if (problem === null) {
      setNotice(t('people.create.done', { name: fields.displayName }));
      await reload();
    }
    return problem;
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
                <li key={person.id}>
                  <span className="row-avatar" aria-hidden="true">
                    {initialsOf(person.displayName)}
                  </span>
                  <span className="row-who">
                    <a className="row-name" href={personPageHash(person.id)}>
                      {person.displayName}
                    </a>
                    <span className="row-sub">{person.email}</span>
                  </span>
                </li>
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
