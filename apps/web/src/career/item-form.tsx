import { useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { CareerProblem } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';

interface ItemFormProps {
  /** `agenda` or `actions`: picks the wording. */
  list: 'agenda' | 'actions';
  disabled: boolean;
  /** Resolves to null on success; the field then empties. */
  onSubmit: (text: string) => Promise<CareerProblem | null>;
}

/** One line of text added to a list of the 1:1. */
export default function ItemForm({ list, disabled, onSubmit }: ItemFormProps) {
  const { t } = useTranslation();
  const [text, setText] = useState('');
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [sending, setSending] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const sent = text;
    if (sent.trim() === '') return; // `required` lets spaces through; the API would answer 400
    setSending(true);
    const outcome = await onSubmit(sent.trim());
    setSending(false);
    setProblem(outcome);
    // Only empty what was sent: text typed while the request was pending stays.
    if (outcome === null) setText((current) => (current === sent ? '' : current));
    input.current?.focus(); // the submit button was disabled while sending, dropping focus
  };

  return (
    <form aria-label={t(`career.${list}.add`)} onSubmit={(event) => void handleSubmit(event)}>
      <label>
        {t(`career.${list}.text`)}
        <input
          ref={input}
          required
          maxLength={500}
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
      </label>
      {problem !== null && <CareerProblemMessage problem={problem} />}
      <button type="submit" disabled={sending || disabled}>
        {t(`career.${list}.add`)}
      </button>
    </form>
  );
}
