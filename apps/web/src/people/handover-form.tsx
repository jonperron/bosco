import { useEffect, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { Problem } from './people-api';
import ProblemMessage from './problem-message';

interface HandoverFormProps {
  label: string;
  onSubmit: (toManagerEmail: string) => Promise<Problem | null>;
  onCancel: () => void;
}

/**
 * Hands a person over to another manager, named by the email they sign in with. The API offers
 * no directory of managers, so the manager types it.
 */
export default function HandoverForm({ label, onSubmit, onCancel }: HandoverFormProps) {
  const { t } = useTranslation();
  const [toManagerEmail, setToManagerEmail] = useState('');
  const [problem, setProblem] = useState<Problem | null>(null);
  const [sending, setSending] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    input.current?.focus();
  }, []);

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSending(true);
    const outcome = await onSubmit(toManagerEmail.trim());
    setSending(false);
    setProblem(outcome);
  };

  return (
    <form aria-label={label} onSubmit={(event) => void handleSubmit(event)}>
      <label>
        {t('people.handover.managerEmail')}
        <input
          ref={input}
          type="email"
          autoComplete="off"
          required
          value={toManagerEmail}
          onChange={(event) => setToManagerEmail(event.target.value)}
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
