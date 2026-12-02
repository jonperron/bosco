import { useId, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import {
  addKeyResult,
  linkOneOnOne,
  removeKeyResult,
  unlinkOneOnOne,
  updateObjective,
} from './objectives-api';
import type { Objective, ObjectiveFields } from './objectives-api';
import ObjectiveForm from './objective-form';
import type { CareerProblem, OneOnOneSummary } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import { useFormatDate, useFormatDay } from './use-format-date';

interface ObjectiveCardProps {
  objective: Objective;
  /** The person's 1:1s I can see: they name the linked ones, the active ones can be linked. */
  oneOnOnes: OneOnOneSummary[];
  /** A write succeeded, or found the objective gone: the tab reloads. */
  onChanged: () => Promise<void>;
}

/** One objective: status, progress, key results and the 1:1s it was discussed in. */
export default function ObjectiveCard({ objective, oneOnOnes, onChanged }: ObjectiveCardProps) {
  const { t } = useTranslation();
  const formatDate = useFormatDate();
  const formatDay = useFormatDay();
  const titleId = useId();
  const [editing, setEditing] = useState(false);
  const editButton = useRef<HTMLButtonElement>(null);
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [sending, setSending] = useState(false);
  const [keyResult, setKeyResult] = useState('');
  const { id, title } = objective;
  // Only an active 1:1 of mine (not read only) can be linked; the API refuses the others.
  const linkable = oneOnOnes.filter(
    (summary) => !summary.readOnly && !objective.oneOnOneIds.includes(summary.id),
  );
  const [picked, setPicked] = useState('');
  const toLink = linkable.some((summary) => summary.id === picked) ? picked : linkable[0]?.id;

  // One action at a time: its outcome replaces the last alert.
  const run = async (call: () => Promise<CareerProblem | null>): Promise<boolean> => {
    setSending(true);
    const outcome = await call();
    setSending(false);
    setProblem(outcome);
    if (outcome === null || outcome === 'objective_not_found') await onChanged();
    return outcome === null;
  };

  // The form, and the focus in it, are gone: give it back to the button that opened it.
  const closeForm = () => {
    setEditing(false);
    editButton.current?.focus();
  };

  const save = async (fields: ObjectiveFields): Promise<CareerProblem | null> => {
    const outcome = await updateObjective(id, fields);
    if (outcome === null) {
      closeForm();
      await onChanged();
    }
    return outcome;
  };

  const addResult = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (keyResult.trim() === '') return;
    if (await run(() => addKeyResult(id, keyResult.trim()))) setKeyResult('');
  };

  const linkedLabel = (oneOnOneId: string) => {
    const summary = oneOnOnes.find((candidate) => candidate.id === oneOnOneId);
    return summary === undefined
      ? t('career.objectives.hiddenOneOnOne')
      : t('career.objectives.oneOnOneOf', { date: formatDate(summary.scheduledAt) });
  };

  return (
    <article aria-labelledby={titleId}>
      <h4 id={titleId}>{title}</h4>
      <p>
        <span className="objective-status">
          {t(`career.objectives.status.${objective.status}`)}
        </span>{' '}
        {objective.dueOn === null
          ? t('career.objectives.noDue')
          : t('career.objectives.due', { date: formatDay(objective.dueOn) })}
        {' · '}
        {t('career.objectives.set', { date: formatDay(objective.setOn) })}
      </p>
      <p>
        <progress
          aria-label={t('career.objectives.progress')}
          max={100}
          value={objective.progress}
        />{' '}
        {t('career.objectives.percent', { progress: objective.progress })}
      </p>
      {objective.keyResults.length === 0 ? (
        <p>{t('career.objectives.noKeyResults')}</p>
      ) : (
        <ul aria-label={t('career.objectives.keyResults')}>
          {objective.keyResults.map((result) => (
            <li key={result.id}>
              {result.text}{' '}
              <button
                type="button"
                disabled={sending}
                aria-label={t('career.objectives.removeKeyResult', { text: result.text })}
                onClick={() => void run(() => removeKeyResult(id, result.id))}
              >
                {t('career.objectives.removeButton')}
              </button>
            </li>
          ))}
        </ul>
      )}
      <form
        aria-label={t('career.objectives.keyResultForm', { title })}
        onSubmit={(event) => void addResult(event)}
      >
        <label>
          {t('career.objectives.newKeyResult')}
          <input
            required
            maxLength={500}
            value={keyResult}
            onChange={(event) => setKeyResult(event.target.value)}
          />
        </label>
        <button type="submit" disabled={sending}>
          {t('career.objectives.addKeyResult')}
        </button>
      </form>
      <p>{t('career.objectives.linkedCount', { count: objective.oneOnOneIds.length })}</p>
      {objective.oneOnOneIds.length > 0 && (
        <ul aria-label={t('career.objectives.linked')}>
          {objective.oneOnOneIds.map((oneOnOneId) => (
            <li key={oneOnOneId}>
              {linkedLabel(oneOnOneId)}{' '}
              <button
                type="button"
                disabled={sending}
                aria-label={t('career.objectives.unlink', { oneOnOne: linkedLabel(oneOnOneId) })}
                onClick={() => void run(() => unlinkOneOnOne(id, oneOnOneId))}
              >
                {t('career.objectives.unlinkButton')}
              </button>
            </li>
          ))}
        </ul>
      )}
      {toLink === undefined ? (
        <p>{t('career.objectives.noLinkable')}</p>
      ) : (
        <p>
          <label>
            {t('career.objectives.pickOneOnOne')}
            <select value={toLink} onChange={(event) => setPicked(event.target.value)}>
              {linkable.map((summary) => (
                <option key={summary.id} value={summary.id}>
                  {formatDate(summary.scheduledAt)}
                </option>
              ))}
            </select>
          </label>{' '}
          <button
            type="button"
            disabled={sending}
            onClick={() => void run(() => linkOneOnOne(id, toLink))}
          >
            {t('career.objectives.link')}
          </button>
        </p>
      )}
      {problem !== null && <CareerProblemMessage problem={problem} />}
      <button
        ref={editButton}
        type="button"
        aria-expanded={editing}
        aria-label={t('career.objectives.edit', { title })}
        onClick={() => setEditing(!editing)}
      >
        {t('career.objectives.editButton')}
      </button>
      {editing && <ObjectiveForm objective={objective} onSubmit={save} onCancel={closeForm} />}
    </article>
  );
}
