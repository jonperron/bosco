import { useEffect, useId, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { loadPeople } from '../people/people-api';
import type { PeopleList } from '../people/people-api';
import PlanBuilder from './plan-builder';

/** Career & training > Plan builder: pick one of my people, then build their plan. */
export default function PlanBuilderPanel() {
  const { t } = useTranslation();
  const [people, setPeople] = useState<PeopleList | null>(null);
  const [personId, setPersonId] = useState('');
  const headingId = useId();

  useEffect(() => {
    let current = true;
    void loadPeople().then((loaded) => {
      if (current) setPeople(loaded);
    });
    return () => {
      current = false;
    };
  }, []);

  const person =
    people?.kind === 'loaded' ? people.people.find((each) => each.id === personId) : undefined;

  return (
    <section id="plan-builder" aria-labelledby={headingId}>
      <h2 id={headingId}>{t('career.plan.title')}</h2>
      <p role="status">{people === null ? t('people.list.loading') : ''}</p>
      {people?.kind === 'failed' && <p role="alert">{t(`people.problem.${people.problem}`)}</p>}
      {people?.kind === 'loaded' && people.people.length === 0 && <p>{t('people.list.empty')}</p>}
      {people?.kind === 'loaded' && people.people.length > 0 && (
        <label>
          {t('career.plan.person')}
          <select value={personId} onChange={(event) => setPersonId(event.target.value)}>
            <option value="">{t('career.placement.pick')}</option>
            {people.people.map((each) => (
              <option key={each.id} value={each.id}>
                {each.displayName}
              </option>
            ))}
          </select>
        </label>
      )}
      {person !== undefined && (
        <PlanBuilder
          key={person.id}
          personId={person.id}
          name={person.displayName}
          headingLevel={3}
        />
      )}
    </section>
  );
}
