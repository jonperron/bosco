import { useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useFormatMoney } from './money';
import type { CareerProblem } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import {
  createTrainingItem,
  removeTrainingItem,
  TRAINING_STATUSES,
  updateTrainingItem,
} from './training-api';
import type { TrainingItem, TrainingItemFields, TrainingView } from './training-api';
import TrainingItemForm from './training-item-form';

interface TrainingItemsProps {
  personId: string;
  view: TrainingView;
  /** A write succeeded: the tab reloads. */
  onChanged: () => Promise<void>;
}

const FILTERS = ['all', ...TRAINING_STATUSES] as const;
type Filter = (typeof FILTERS)[number];

/** Fields of an item as stored, to write it back with one change; no team keeps the stored one. */
function fieldsOf(item: TrainingItem): TrainingItemFields {
  const { year, title, type, competencyId, whenText, costCents, status, draft } = item;
  return { year, title, type, competencyId, whenText, costCents, status, draft };
}

/** The planned learning: filter by status, add, edit, confirm a draft, remove. */
export default function TrainingItems({ personId, view, onChanged }: TrainingItemsProps) {
  const { t } = useTranslation();
  const formatMoney = useFormatMoney();
  const [filter, setFilter] = useState<Filter>('all');
  // 'new' for the add form, an item id for its edit form.
  const [editing, setEditing] = useState<string | null>(null);
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [sending, setSending] = useState(false);
  const headingId = useId();
  const heading = useRef<HTMLHeadingElement>(null);
  const competencies = view.path?.competencies ?? [];
  const teams = view.teams.map(({ id, name }) => ({ id, name }));
  const loaded = Object.values(view.budgets).find((budget) => budget.kind === 'loaded');
  const currency = loaded?.kind === 'loaded' ? loaded.value.currency : null;
  const edited = view.items.find((item) => item.id === editing);
  const shown = view.items.filter((item) => filter === 'all' || item.status === filter);
  const skillName = (id: string | null) =>
    id === null
      ? ''
      : (competencies.find((competency) => competency.id === id)?.name ??
        t('career.skills.offPath'));

  const submit = async (fields: TrainingItemFields): Promise<CareerProblem | null> => {
    setProblem(null);
    const outcome =
      editing === 'new' || editing === null
        ? await createTrainingItem(personId, fields)
        : await updateTrainingItem(personId, editing, fields);
    if (outcome === null) {
      setEditing(null);
      await onChanged();
      heading.current?.focus(); // the form, and the focus in it, are gone
    }
    return outcome;
  };

  // One row action at a time: its outcome replaces the last alert.
  const run = async (call: () => Promise<CareerProblem | null>) => {
    setSending(true);
    const outcome = await call();
    setSending(false);
    setProblem(outcome);
    if (outcome === null || outcome === 'training_item_not_found') await onChanged();
    heading.current?.focus(); // the row, or its button, may be gone after the reload
  };

  const form = (item: TrainingItem | null) => (
    <TrainingItemForm
      key={item?.id ?? 'new'}
      item={item}
      competencies={competencies}
      teams={teams}
      onSubmit={submit}
      onCancel={() => setEditing(null)}
    />
  );

  return (
    <section aria-labelledby={headingId}>
      <h4 id={headingId} ref={heading} tabIndex={-1}>
        {t('career.training.listTitle')}
      </h4>
      <div role="group" aria-label={t('career.training.filter')}>
        {FILTERS.map((value) => (
          <button
            key={value}
            type="button"
            aria-pressed={filter === value}
            onClick={() => setFilter(value)}
          >
            {value === 'all' ? t('career.training.all') : t(`career.training.status.${value}`)}
          </button>
        ))}
      </div>
      {shown.length === 0 ? (
        <p>{t('career.training.empty')}</p>
      ) : (
        <table aria-labelledby={headingId}>
          <thead>
            <tr>
              <th scope="col">{t('career.training.field.title')}</th>
              <th scope="col">{t('career.training.field.type')}</th>
              <th scope="col">{t('career.training.field.skill')}</th>
              <th scope="col">{t('career.training.field.when')}</th>
              <th scope="col">{t('career.training.field.cost')}</th>
              <th scope="col">{t('career.training.field.status')}</th>
              <th scope="col">{t('career.training.actions')}</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((item) => (
              <tr key={item.id}>
                <th scope="row">
                  {item.title}
                  {item.draft && ` · ${t('career.training.draft')}`}
                </th>
                <td>{t(`career.training.type.${item.type}`)}</td>
                <td>{skillName(item.competencyId)}</td>
                <td>{t('career.training.when', { when: item.whenText, year: item.year })}</td>
                <td>
                  {item.costCents === null
                    ? t('career.training.noCost')
                    : formatMoney(item.costCents, currency)}
                </td>
                <td>{t(`career.training.status.${item.status}`)}</td>
                <td>
                  {item.draft && (
                    <button
                      type="button"
                      disabled={sending}
                      aria-label={t('career.training.confirm', { title: item.title })}
                      onClick={() =>
                        void run(() =>
                          updateTrainingItem(personId, item.id, {
                            ...fieldsOf(item),
                            draft: false,
                          }),
                        )
                      }
                    >
                      {t('career.training.confirmButton')}
                    </button>
                  )}
                  <button
                    type="button"
                    aria-expanded={editing === item.id}
                    aria-label={t('career.training.edit', { title: item.title })}
                    onClick={() => setEditing(editing === item.id ? null : item.id)}
                  >
                    {t('career.training.editButton')}
                  </button>
                  <button
                    type="button"
                    disabled={sending}
                    aria-label={t('career.training.remove', { title: item.title })}
                    onClick={() => void run(() => removeTrainingItem(personId, item.id))}
                  >
                    {t('career.training.removeButton')}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {problem !== null && <CareerProblemMessage problem={problem} />}
      {edited !== undefined && form(edited)}
      <button
        type="button"
        aria-expanded={editing === 'new'}
        onClick={() => setEditing(editing === 'new' ? null : 'new')}
      >
        {t('career.training.add')}
      </button>
      {editing === 'new' && form(null)}
    </section>
  );
}
