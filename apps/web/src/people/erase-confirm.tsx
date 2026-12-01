import { useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { EraseFailure } from './people-api';
import ProblemMessage from './problem-message';

interface EraseConfirmProps {
  /** Names who is erased: the group's accessible name. */
  title: string;
  /** What goes, and that it cannot be undone. */
  warning: string;
  confirmLabel: string;
  /** Whose wording the problems take: a person I manage, or myself. */
  action: 'erase' | 'eraseSelf';
  /** Runs the erasure: null when it went through (the parent then unmounts this). */
  onConfirm: () => Promise<EraseFailure | null>;
  onCancel: () => void;
}

/**
 * The explicit confirm step of a GDPR erasure. Focus starts on Cancel, the safe choice, and
 * Escape cancels; the parent gives focus back to the button that opened it.
 */
export default function EraseConfirm({
  title,
  warning,
  confirmLabel,
  action,
  onConfirm,
  onCancel,
}: EraseConfirmProps) {
  const { t } = useTranslation();
  const [failure, setFailure] = useState<EraseFailure | null>(null);
  const [sending, setSending] = useState(false);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const titleId = useId();
  const warningId = useId();

  useEffect(() => {
    cancelButton.current?.focus();
  }, []);

  const confirm = async () => {
    setSending(true);
    const outcome = await onConfirm();
    if (outcome === null) return; // erased: the parent has removed this step
    setSending(false);
    setFailure(outcome);
  };

  return (
    <div
      role="group"
      aria-labelledby={titleId}
      aria-describedby={warningId}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && !sending) onCancel();
      }}
    >
      <p id={titleId}>
        <strong>{title}</strong>
      </p>
      <p id={warningId}>{warning}</p>
      {failure !== null && (
        <ProblemMessage
          action={action}
          problem={failure.problem}
          retryAfterSeconds={failure.retryAfterSeconds}
        />
      )}
      <button type="button" disabled={sending} onClick={() => void confirm()}>
        {confirmLabel}
      </button>{' '}
      <button ref={cancelButton} type="button" disabled={sending} onClick={onCancel}>
        {t('people.form.cancel')}
      </button>
    </div>
  );
}
