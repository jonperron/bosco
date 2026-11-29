import { useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { Person, Problem } from '../people/people-api';
import ProblemMessage from '../people/problem-message';

interface AddMemberFormProps {
  /** The people I manage who are not in the team yet. */
  candidates: Person[];
  onSubmit: (person: Person) => Promise<Problem | null>;
}

/** Adds one of the people I manage to the team. */
export default function AddMemberForm({ candidates, onSubmit }: AddMemberFormProps) {
  const { t } = useTranslation();
  const [personId, setPersonId] = useState('');
  const [problem, setProblem] = useState<Problem | null>(null);
  const [sending, setSending] = useState(false);

  // After a reload the chosen person may have left the candidates: the choice is void then.
  const person = candidates.find((candidate) => candidate.id === personId);

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (person === undefined) return;
    setSending(true);
    const outcome = await onSubmit(person);
    setSending(false);
    setProblem(outcome);
    if (outcome === null) setPersonId('');
  };

  return (
    <form aria-label={t('teams.add.title')} onSubmit={(event) => void handleSubmit(event)}>
      <label>
        {t('teams.add.person')}
        <select
          required
          disabled={sending}
          value={person?.id ?? ''}
          onChange={(event) => setPersonId(event.target.value)}
        >
          <option value="">{t('teams.add.choose')}</option>
          {candidates.map((candidate) => (
            <option key={candidate.id} value={candidate.id}>
              {candidate.displayName}
            </option>
          ))}
        </select>
      </label>
      {problem !== null && <ProblemMessage scope="teams" action="add" problem={problem} />}
      <button type="submit" disabled={sending}>
        {t('teams.add.submit')}
      </button>
    </form>
  );
}
