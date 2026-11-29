import { useEffect, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { PersonFields, Problem } from './people-api';
import ProblemMessage from './problem-message';

interface PersonFormProps {
  action: 'create' | 'edit';
  label: string;
  initial: PersonFields;
  /** Resolves to null on success; the form then empties (create) or its parent closes it. */
  onSubmit: (fields: PersonFields) => Promise<Problem | null>;
  onCancel?: () => void;
}

/** Name and email of a person, for adding one or editing one. */
export default function PersonForm({
  action,
  label,
  initial,
  onSubmit,
  onCancel,
}: PersonFormProps) {
  const { t } = useTranslation();
  const [fields, setFields] = useState(initial);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [sending, setSending] = useState(false);
  const nameInput = useRef<HTMLInputElement>(null);

  // An edit form opens on a button press: move focus into it.
  useEffect(() => {
    if (action === 'edit') nameInput.current?.focus();
  }, [action]);

  // An edit form closes on success, which would discard what is typed meanwhile.
  const lockWhileSending = sending && action === 'edit';

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSending(true);
    const outcome = await onSubmit(fields);
    setSending(false);
    setProblem(outcome);
    // Only empty what was sent: a draft typed while the request was pending stays.
    if (outcome === null) setFields((current) => (current === fields ? initial : current));
  };

  return (
    <form aria-label={label} onSubmit={(event) => void handleSubmit(event)}>
      <label>
        {t('people.form.name')}
        <input
          ref={nameInput}
          required
          readOnly={lockWhileSending}
          maxLength={200}
          value={fields.displayName}
          onChange={(event) => setFields({ ...fields, displayName: event.target.value })}
        />
      </label>
      <label>
        {t('people.form.email')}
        <input
          type="email"
          required
          readOnly={lockWhileSending}
          maxLength={320}
          value={fields.email}
          onChange={(event) => setFields({ ...fields, email: event.target.value })}
        />
      </label>
      {problem !== null && <ProblemMessage action={action} problem={problem} />}
      <button type="submit" disabled={sending}>
        {t(action === 'create' ? 'people.create.submit' : 'people.edit.submit')}
      </button>
      {onCancel !== undefined && (
        <button type="button" disabled={sending} onClick={onCancel}>
          {t('people.form.cancel')}
        </button>
      )}
    </form>
  );
}
