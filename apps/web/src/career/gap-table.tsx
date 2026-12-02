import { useEffect, useRef, useState } from 'react';
import type { FormEvent, Ref } from 'react';
import { useTranslation } from 'react-i18next';
import type { TFunction } from 'i18next';

import type { CareerProblem } from './one-on-ones-api';
import { saveAssessment } from './plan-builder-api';
import type { GapRow } from './plan-builder-api';
import CareerProblemMessage from './problem-message';

const LEVELS = [1, 2, 3, 4, 5];

/** "At level", "+1 level", "+n levels"; a dash when there is no gap to measure. */
export function gapLabel(t: TFunction, gap: number | null): string {
  if (gap === null) return '—';
  return gap <= 0 ? t('career.plan.atLevel') : t('career.plan.up', { count: gap });
}

/** Why a row cannot be picked, or why it needs a talk first; empty when there is nothing to say. */
export function rowNote(t: TFunction, row: GapRow): string {
  if (row.selfLevel === null || row.managerLevel === null) return t('career.plan.notAssessed');
  if (row.expectedLevel === null) return t('career.plan.noExpected');
  return row.talkItThrough ? t('career.plan.talk') : '';
}

interface GapTableProps {
  personId: string;
  rows: GapRow[];
  /** An assessment was saved: the gap reloads. */
  onAssessed: () => Promise<void>;
}

/** Step 2: per competency, both views, the expectation at the target and the gap. */
export default function GapTable({ personId, rows, onAssessed }: GapTableProps) {
  const { t } = useTranslation();
  const [editing, setEditing] = useState<string | null>(null);
  // The form is gone: focus goes back to the button that opened it.
  const [returnTo, setReturnTo] = useState<string | null>(null);
  const returnButton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (editing === null && returnTo !== null) returnButton.current?.focus();
  }, [editing, returnTo]);

  return (
    <table aria-label={t('career.plan.gapTable')}>
      <thead>
        <tr>
          <th scope="col">{t('career.plan.competency')}</th>
          <th scope="col">{t('career.plan.self')}</th>
          <th scope="col">{t('career.plan.manager')}</th>
          <th scope="col">{t('career.plan.expected')}</th>
          <th scope="col">{t('career.plan.gap')}</th>
          <th scope="col">{t('career.training.actions')}</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => {
          const note = rowNote(t, row);
          return (
            <tr key={row.competencyId} className={row.talkItThrough ? 'gap-talk' : undefined}>
              <th scope="row">
                {row.name}
                {note !== '' && <span className="row-sub">{note}</span>}
              </th>
              <td>{row.selfLevel ?? '—'}</td>
              <td>{row.managerLevel ?? '—'}</td>
              <td>{row.expectedLevel ?? '—'}</td>
              <td>{gapLabel(t, row.gap)}</td>
              <td>
                {editing === row.competencyId ? (
                  <AssessmentForm
                    personId={personId}
                    row={row}
                    onDone={async (saved) => {
                      if (saved) await onAssessed();
                      setEditing(null);
                    }}
                  />
                ) : (
                  <button
                    ref={row.competencyId === returnTo ? returnButton : undefined}
                    type="button"
                    aria-label={t('career.plan.assess', { name: row.name })}
                    onClick={() => {
                      setEditing(row.competencyId);
                      setReturnTo(row.competencyId);
                    }}
                  >
                    {t('career.plan.assessButton')}
                  </button>
                )}
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

interface AssessmentFormProps {
  personId: string;
  row: GapRow;
  /** Saved (true) or cancelled (false). */
  onDone: (saved: boolean) => Promise<void>;
}

/** The manager types what the person said and their own view; it replaces the last assessment. */
function AssessmentForm({ personId, row, onDone }: AssessmentFormProps) {
  const { t } = useTranslation();
  const [selfLevel, setSelfLevel] = useState(String(row.selfLevel ?? 1));
  const [managerLevel, setManagerLevel] = useState(String(row.managerLevel ?? 1));
  const [sending, setSending] = useState(false);
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const firstField = useRef<HTMLSelectElement>(null);
  useEffect(() => firstField.current?.focus(), []);

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setSending(true);
    const outcome = await saveAssessment(personId, row.competencyId, {
      selfLevel: Number(selfLevel),
      managerLevel: Number(managerLevel),
    });
    setSending(false);
    setProblem(outcome);
    if (outcome === null) await onDone(true);
  };

  const levelSelect = (
    label: string,
    value: string,
    set: (level: string) => void,
    ref?: Ref<HTMLSelectElement>,
  ) => (
    <label>
      {label}
      <select ref={ref} value={value} onChange={(event) => set(event.target.value)}>
        {LEVELS.map((level) => (
          <option key={level} value={level}>
            {level}
          </option>
        ))}
      </select>
    </label>
  );

  return (
    <form
      aria-label={t('career.plan.assess', { name: row.name })}
      onSubmit={(event) => void submit(event)}
    >
      {levelSelect(t('career.plan.selfField'), selfLevel, setSelfLevel, firstField)}
      {levelSelect(t('career.plan.managerField'), managerLevel, setManagerLevel)}
      {problem !== null && <CareerProblemMessage problem={problem} />}
      <button type="submit" disabled={sending}>
        {t('career.plan.assessSubmit')}
      </button>
      <button type="button" disabled={sending} onClick={() => void onDone(false)}>
        {t('career.training.form.cancel')}
      </button>
    </form>
  );
}
