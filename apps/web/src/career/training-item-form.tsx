import { useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import { centsToInput, parseCents } from './money';
import type { CareerProblem } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import { TRAINING_STATUSES, TRAINING_TYPES } from './training-api';
import type { TrainingItem, TrainingItemFields } from './training-api';

export interface Choice {
  id: string;
  name: string;
}

interface TrainingItemFormProps {
  /** The item to edit (stored, or kept by the plan builder until its save); null to add one. */
  item: TrainingItem | TrainingItemFields | null;
  /** The competencies of the person's path, to pick the skill from. */
  competencies: Choice[];
  /** My teams: the pools a cost can be charged to. */
  teams: Choice[];
  /** Resolves to null on success. */
  onSubmit: (fields: TrainingItemFields) => Promise<CareerProblem | null>;
  onCancel: () => void;
  /** A cost needs a team picked here: no default team (the plan builder). */
  teamRequired?: boolean;
}

/** The option picked, narrowed to the known values. */
function oneOf<T extends string>(values: readonly T[], picked: string, fallback: T): T {
  return values.find((value) => value === picked) ?? fallback;
}

/** Adds or edits one training item: a write replaces every field. */
export default function TrainingItemForm({
  item,
  competencies,
  teams,
  onSubmit,
  onCancel,
  teamRequired = false,
}: TrainingItemFormProps) {
  const { t } = useTranslation();
  const [title, setTitle] = useState(item?.title ?? '');
  const [type, setType] = useState<TrainingItem['type']>(item?.type ?? 'course');
  const [competencyId, setCompetencyId] = useState(item?.competencyId ?? '');
  const [year, setYear] = useState(String(item?.year ?? new Date().getFullYear()));
  const [whenText, setWhenText] = useState(item?.whenText ?? '');
  const [cost, setCost] = useState(centsToInput(item?.costCents ?? null));
  // '' sends no team: the API keeps the stored one, or picks the person's team.
  const [teamId, setTeamId] = useState(
    teams.some((team) => team.id === item?.budgetTeamId) ? (item?.budgetTeamId ?? '') : '',
  );
  const [status, setStatus] = useState<TrainingItem['status']>(item?.status ?? 'planned');
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [sending, setSending] = useState(false);
  const action = item === null ? 'add' : 'edit';
  const costCents = parseCents(cost);
  // The stored pool is another manager's team (after a hand-over): it can only be kept.
  const foreignTeam = item?.budgetTeamId != null && teamId === '' && item.costCents !== null;

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (title.trim() === '' || Number.isNaN(costCents)) return;
    setSending(true);
    const outcome = await onSubmit({
      year: Number(year),
      title: title.trim(),
      type,
      competencyId: competencyId === '' ? null : competencyId,
      whenText: whenText.trim(),
      costCents,
      ...(teamId !== '' && { budgetTeamId: teamId }),
      status,
      draft: item?.draft ?? false,
    });
    setSending(false);
    setProblem(outcome);
  };

  return (
    <form
      aria-label={t(`career.training.form.${action}`)}
      onSubmit={(event) => void handleSubmit(event)}
    >
      <label>
        {t('career.training.field.title')}
        <input
          required
          maxLength={200}
          value={title}
          onChange={(event) => setTitle(event.target.value)}
        />
      </label>
      <label>
        {t('career.training.field.type')}
        <select
          value={type}
          onChange={(event) => setType(oneOf(TRAINING_TYPES, event.target.value, type))}
        >
          {TRAINING_TYPES.map((value) => (
            <option key={value} value={value}>
              {t(`career.training.type.${value}`)}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('career.training.field.skill')}
        <select value={competencyId} onChange={(event) => setCompetencyId(event.target.value)}>
          <option value="">{t('career.training.noSkill')}</option>
          {item?.competencyId != null &&
            !competencies.some((competency) => competency.id === item.competencyId) && (
              <option value={item.competencyId}>{t('career.skills.offPath')}</option>
            )}
          {competencies.map((competency) => (
            <option key={competency.id} value={competency.id}>
              {competency.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('career.training.field.year')}
        <input
          type="number"
          required
          min={2000}
          max={2100}
          value={year}
          onChange={(event) => setYear(event.target.value)}
        />
      </label>
      <label>
        {t('career.training.field.when')}
        <input
          maxLength={100}
          value={whenText}
          onChange={(event) => setWhenText(event.target.value)}
        />
      </label>
      <label>
        {t('career.training.field.cost')}
        <input
          inputMode="decimal"
          value={cost}
          aria-invalid={Number.isNaN(costCents)}
          onChange={(event) => setCost(event.target.value)}
        />
      </label>
      {Number.isNaN(costCents) && <p role="alert">{t('career.training.badCost')}</p>}
      <label>
        {t('career.training.field.team')}
        <select
          value={teamId}
          // The API's rule, mirrored: the browser asks for a team; the server stays the authority.
          required={teamRequired && costCents !== null}
          onChange={(event) => setTeamId(event.target.value)}
        >
          <option value="">
            {teamRequired
              ? t('career.training.chooseTeam')
              : foreignTeam
                ? t('career.training.keepTeam')
                : t('career.training.defaultTeam')}
          </option>
          {teams.map((team) => (
            <option key={team.id} value={team.id}>
              {team.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('career.training.field.status')}
        <select
          value={status}
          onChange={(event) => setStatus(oneOf(TRAINING_STATUSES, event.target.value, status))}
        >
          {TRAINING_STATUSES.map((value) => (
            <option key={value} value={value}>
              {t(`career.training.status.${value}`)}
            </option>
          ))}
        </select>
      </label>
      {problem !== null && <CareerProblemMessage problem={problem} />}
      <button type="submit" disabled={sending}>
        {t(`career.training.form.${action}Submit`)}
      </button>
      <button type="button" onClick={onCancel}>
        {t('career.training.form.cancel')}
      </button>
    </form>
  );
}
