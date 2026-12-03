import { useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useFormatMoney } from './money';
import type { CareerProblem } from './one-on-ones-api';
import { MAX_ITEMS } from './plan-builder-api';
import type { TrainingItemFields } from './training-api';
import TrainingItemForm from './training-item-form';
import type { Choice } from './training-item-form';

/** An item kept in the builder until the save; the key only tells the rows apart. */
export interface PlanItem {
  key: number;
  fields: TrainingItemFields;
}

interface PlanItemsProps {
  items: PlanItem[];
  onChange: (items: PlanItem[]) => void;
  /** The picked skills: an item may grow one of them. */
  competencies: Choice[];
  teams: Choice[];
  /** The save is running: the list cannot change. */
  disabled: boolean;
  headingLevel: 4 | 5;
}

/** Step 4's training items: added, edited and removed here, written as drafts by the save. */
export default function PlanItems({
  items,
  onChange,
  competencies,
  teams,
  disabled,
  headingLevel,
}: PlanItemsProps) {
  const { t } = useTranslation();
  const formatMoney = useFormatMoney();
  // 'new' for the add form, an item key for its edit form.
  const [editing, setEditing] = useState<number | 'new' | null>(null);
  const nextKey = useRef(0);
  const heading = useRef<HTMLHeadingElement>(null);
  const headingId = useId();
  const Heading = headingLevel === 4 ? 'h4' : 'h5';

  // The form, or the row, and the focus in it are gone: focus goes back to the heading.
  const done = (next: PlanItem[]) => {
    onChange(next);
    setEditing(null);
    heading.current?.focus();
  };

  const submit = (fields: TrainingItemFields): Promise<CareerProblem | null> => {
    done(
      editing === 'new' || editing === null
        ? [...items, { key: nextKey.current++, fields }]
        : items.map((item) => (item.key === editing ? { ...item, fields } : item)),
    );
    return Promise.resolve(null);
  };

  const form = (item: PlanItem | null) => (
    <TrainingItemForm
      key={item?.key ?? 'new'}
      item={item?.fields ?? null}
      competencies={competencies}
      teams={teams}
      teamRequired
      onSubmit={submit}
      onCancel={() => setEditing(null)}
    />
  );
  const edited = items.find((item) => item.key === editing);

  return (
    <section aria-labelledby={headingId}>
      <Heading id={headingId} ref={heading} tabIndex={-1}>
        {t('career.plan.items')}
      </Heading>
      {items.length === 0 ? (
        <p>{t('career.plan.noItems')}</p>
      ) : (
        <ul aria-label={t('career.plan.itemList')}>
          {items.map(({ key, fields }) => (
            <li key={key}>
              {fields.title} · {t(`career.training.type.${fields.type}`)} ·{' '}
              {competencies.find((competency) => competency.id === fields.competencyId)?.name ??
                t('career.training.noSkill')}{' '}
              ·{' '}
              {fields.costCents === null
                ? t('career.training.noCost')
                : formatMoney(fields.costCents, null)}{' '}
              <button
                type="button"
                disabled={disabled}
                aria-expanded={editing === key}
                aria-label={t('career.training.edit', { title: fields.title })}
                onClick={() => setEditing(editing === key ? null : key)}
              >
                {t('career.training.editButton')}
              </button>
              <button
                type="button"
                disabled={disabled}
                aria-label={t('career.training.remove', { title: fields.title })}
                onClick={() => done(items.filter((item) => item.key !== key))}
              >
                {t('career.training.removeButton')}
              </button>
            </li>
          ))}
        </ul>
      )}
      {edited !== undefined && form(edited)}
      <button
        type="button"
        disabled={disabled || items.length >= MAX_ITEMS}
        aria-expanded={editing === 'new'}
        onClick={() => setEditing(editing === 'new' ? null : 'new')}
      >
        {t('career.training.add')}
      </button>
      {editing === 'new' && form(null)}
    </section>
  );
}
