import { useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import { OBJECTIVE_STATUSES } from './objectives-api';
import type { Objective, ObjectiveFields } from './objectives-api';
import type { CareerProblem } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';

interface ObjectiveFormProps {
  /** The objective to edit; null to add one. */
  objective: Objective | null;
  /** Resolves to null on success. */
  onSubmit: (fields: ObjectiveFields) => Promise<CareerProblem | null>;
  onCancel: () => void;
}

/** Adds or edits one objective: its title, due date, status and progress. */
export default function ObjectiveForm({ objective, onSubmit, onCancel }: ObjectiveFormProps) {
  const { t } = useTranslation();
  const [title, setTitle] = useState(objective?.title ?? '');
  const [dueOn, setDueOn] = useState(objective?.dueOn ?? '');
  const [status, setStatus] = useState<Objective['status']>(objective?.status ?? 'on_track');
  const [progress, setProgress] = useState(String(objective?.progress ?? 0));
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [sending, setSending] = useState(false);
  const action = objective === null ? 'add' : 'edit';

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (title.trim() === '') {
      setProblem('invalid');
      return;
    }
    setSending(true);
    const outcome = await onSubmit({
      title: title.trim(),
      dueOn: dueOn === '' ? null : dueOn,
      status,
      progress: Number(progress),
    });
    setSending(false);
    setProblem(outcome);
  };

  return (
    <form
      aria-label={t(`career.objectives.form.${action}`)}
      onSubmit={(event) => void handleSubmit(event)}
    >
      <label>
        {t('career.objectives.field.title')}
        <input
          required
          maxLength={200}
          value={title}
          onChange={(event) => setTitle(event.target.value)}
        />
      </label>
      <label>
        {t('career.objectives.field.dueOn')}
        <input type="date" value={dueOn} onChange={(event) => setDueOn(event.target.value)} />
      </label>
      <label>
        {t('career.objectives.field.status')}
        <select
          value={status}
          onChange={(event) =>
            setStatus(OBJECTIVE_STATUSES.find((value) => value === event.target.value) ?? status)
          }
        >
          {OBJECTIVE_STATUSES.map((value) => (
            <option key={value} value={value}>
              {t(`career.objectives.status.${value}`)}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('career.objectives.field.progress')}
        <input
          type="number"
          required
          min={0}
          max={100}
          step={1}
          value={progress}
          onChange={(event) => setProgress(event.target.value)}
        />
      </label>
      {problem !== null && <CareerProblemMessage problem={problem} />}
      <button type="submit" disabled={sending}>
        {t(`career.objectives.form.${action}Submit`)}
      </button>
      {/* A write in flight stays visible: cancelling would hide a change still landing. */}
      <button type="button" disabled={sending} onClick={onCancel}>
        {t('career.objectives.form.cancel')}
      </button>
    </form>
  );
}
