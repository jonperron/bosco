import { useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { Problem } from '../people/people-api';
import ProblemMessage from '../people/problem-message';

interface TeamNameFormProps {
  action: 'create' | 'rename';
  label: string;
  initial: string;
  /** Resolves to null on success; a create form then empties. */
  onSubmit: (name: string) => Promise<Problem | null>;
}

/** The name of a team, for creating one or renaming one. */
export default function TeamNameForm({ action, label, initial, onSubmit }: TeamNameFormProps) {
  const { t } = useTranslation();
  const [name, setName] = useState(initial);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [sending, setSending] = useState(false);

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSending(true);
    const sent = name;
    const outcome = await onSubmit(sent.trim());
    setSending(false);
    setProblem(outcome);
    // Only empty what was sent: a name typed while the request was pending stays.
    if (outcome === null && action === 'create') {
      setName((current) => (current === sent ? '' : current));
    }
  };

  return (
    <form aria-label={label} onSubmit={(event) => void handleSubmit(event)}>
      <label>
        {t('teams.form.name')}
        <input
          required
          // A rename reloads the team on success, which would discard what is typed meanwhile.
          readOnly={sending && action === 'rename'}
          maxLength={200}
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
      </label>
      {problem !== null && <ProblemMessage scope="teams" action={action} problem={problem} />}
      <button type="submit" disabled={sending}>
        {t(`teams.${action}.submit`)}
      </button>
    </form>
  );
}
