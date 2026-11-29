import { useEffect, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { Problem } from './people-api';
import ProblemMessage from './problem-message';

interface HandoverFormProps {
  label: string;
  onSubmit: (toManagerId: string) => Promise<Problem | null>;
  onCancel: () => void;
}

/**
 * Hands a person over to another manager. The API takes the new manager's person id and offers
 * no directory of managers, so the manager types or pastes it.
 */
export default function HandoverForm({ label, onSubmit, onCancel }: HandoverFormProps) {
  const { t } = useTranslation();
  const [toManagerId, setToManagerId] = useState('');
  const [problem, setProblem] = useState<Problem | null>(null);
  const [sending, setSending] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    input.current?.focus();
  }, []);

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSending(true);
    const outcome = await onSubmit(toManagerId.trim());
    setSending(false);
    setProblem(outcome);
  };

  return (
    <form aria-label={label} onSubmit={(event) => void handleSubmit(event)}>
      <label>
        {t('people.handover.managerId')}
        <input
          ref={input}
          required
          value={toManagerId}
          onChange={(event) => setToManagerId(event.target.value)}
        />
      </label>
      {problem !== null && <ProblemMessage action="handover" problem={problem} />}
      <button type="submit" disabled={sending}>
        {t('people.handover.submit')}
      </button>
      <button type="button" disabled={sending} onClick={onCancel}>
        {t('people.form.cancel')}
      </button>
    </form>
  );
}
