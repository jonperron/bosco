import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { loadPeople } from './people-api';
import type { PeopleList } from './people-api';
import PersonDetail from './person-detail';
import ProblemMessage from './problem-message';

interface PersonPageProps {
  personId: string;
  /** The career module runs: the page offers the person's 1:1s, objectives, training, profile. */
  careerEnabled?: boolean;
  /** The example-notes module runs: the page offers the person's 1:1 notes. */
  notesEnabled?: boolean;
}

/** One person I manage, on a page of their own (#person-<id>), with a way back to the list. */
export default function PersonPage({
  personId,
  careerEnabled = false,
  notesEnabled = false,
}: PersonPageProps) {
  const { t } = useTranslation();
  // shortcut: there is no route for one person, so the page loads my list and picks them;
  // add GET /api/people/{id} if managers' lists grow large.
  const [list, setList] = useState<PeopleList | null>(null);
  const [notice, setNotice] = useState('');
  // Handed over or erased from this page: only the notice and the way back stay.
  const [gone, setGone] = useState(false);
  const back = useRef<HTMLAnchorElement>(null);
  const currentId = useRef(personId);
  currentId.current = personId;

  // Only the latest load may set the list: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadPeople();
    if (load === latestLoad.current) setList(loaded);
  }, []);

  // Another person's page starts afresh. Any load started before (the previous person's reload,
  // StrictMode's first run in dev) is superseded and never wins the race.
  useEffect(() => {
    const load = ++latestLoad.current;
    setList(null);
    setNotice('');
    setGone(false);
    void loadPeople().then((loaded) => {
      if (load === latestLoad.current) setList(loaded);
    });
    return () => {
      latestLoad.current += 1;
    };
  }, [personId]);

  const person = list?.kind === 'loaded' ? list.people.find(({ id }) => id === personId) : null;

  return (
    <section id="person">
      <a ref={back} className="back-link" href="#people">
        {t('people.page.back')}
      </a>
      <p role="status">{list === null ? t('people.list.loading') : notice}</p>
      {list?.kind === 'failed' && (
        <>
          <ProblemMessage action="list" problem={list.problem} />
          <button
            type="button"
            onClick={() => {
              setList(null);
              back.current?.focus(); // the button is about to unmount
              void reload();
            }}
          >
            {t('people.list.retry')}
          </button>
        </>
      )}
      {list?.kind === 'loaded' && !gone && person === undefined && (
        <p className="list-empty">{t('people.page.notFound')}</p>
      )}
      {!gone && person && (
        <PersonDetail
          key={person.id}
          person={person}
          careerEnabled={careerEnabled}
          notesEnabled={notesEnabled}
          onChanged={reload}
          onGone={async (message) => {
            // An action started on the previous person's page may end after the page changed.
            if (person.id !== currentId.current) return;
            setNotice(message);
            setGone(true);
            back.current?.focus(); // the person's actions are about to unmount
          }}
        />
      )}
    </section>
  );
}
