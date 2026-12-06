import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import { useFormatMoney, parseCents } from '../career/money';
import { useFormatDay } from '../career/use-format-date';
import type { Problem } from '../people/people-api';
import { localDay } from '../tasks/dates';
import type { Loaded } from './budget-api';
import type { Cell, Field, RowKind, Values } from './row-kinds';

/** The API's amount bound: below 10^12 cents. */
export const MAX_CENTS = 999_999_999_999;

interface RowSectionProps<Row extends { id: string }, Fields> {
  kind: RowKind<Row, Fields>;
  teamId: string;
  year: number;
  currency: string;
  /** The team's earlier expense categories, offered on a `suggest` field. */
  suggestions: readonly string[];
  /** After each successful write: the overview's figures change. */
  onChange: () => void;
}

/** The rows one overview figure sums, with their add, edit and delete forms. */
export default function RowSection<Row extends { id: string }, Fields>({
  kind,
  teamId,
  year,
  currency,
  suggestions,
  onChange,
}: RowSectionProps<Row, Fields>) {
  const { t, i18n } = useTranslation();
  const formatMoney = useFormatMoney();
  const formatDay = useFormatDay();
  const headingId = useId();
  const [rows, setRows] = useState<Loaded<Row[]> | null>(null);
  // null: no form; 'new': the add form; a row: its edit form.
  const [editing, setEditing] = useState<Row | 'new' | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  // One write at a time: a second click while one is pending would write twice.
  const writing = useRef(false);
  const [sending, setSending] = useState(false);

  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const current = ++latestLoad.current;
    const loaded = await kind.api.list(teamId, year);
    if (current === latestLoad.current) setRows(loaded);
  }, [kind, teamId, year]);

  // Bumped when the team or year changes: a write started before then drops its result.
  const selection = useRef(0);
  useEffect(() => {
    setRows(null);
    setEditing(null);
    setProblem(null);
    void reload();
    return () => {
      latestLoad.current += 1;
      selection.current += 1;
    };
  }, [reload]);

  /** Runs one write; `closeForm` after a save, not after a delete beside an open form. */
  async function run(change: () => Promise<Problem | null>, closeForm: boolean) {
    if (writing.current) return;
    writing.current = true;
    setSending(true);
    const started = selection.current;
    try {
      const failed = await change();
      if (started !== selection.current) return;
      setProblem(failed);
      if (failed === null) {
        if (closeForm) setEditing(null);
        onChange();
      }
      await reload();
    } finally {
      writing.current = false;
      setSending(false);
    }
  }

  const monthFormat = new Intl.DateTimeFormat(i18n.language, {
    month: 'long',
    year: 'numeric',
    timeZone: 'UTC',
  });
  const show = (cell: Cell, column: string): string => {
    if ('money' in cell) return formatMoney(cell.money, currency);
    if ('day' in cell) return cell.day === null ? '' : formatDay(cell.day);
    if ('month' in cell) return monthFormat.format(new Date(`${cell.month}-01T00:00:00Z`));
    if ('choice' in cell) return t(`budget.${kind.key}.${column}.${cell.choice}`);
    return cell.text;
  };

  const save = (row: Row | null, body: Fields) =>
    void run(
      () => (row === null ? kind.api.create({ ...body, teamId }) : kind.api.update(row.id, body)),
      true,
    );

  return (
    <section aria-labelledby={headingId}>
      <div className="card-head">
        <h3 id={headingId}>{t(`budget.${kind.key}.title`)}</h3>
        <button
          type="button"
          onClick={() => {
            setProblem(null);
            setEditing('new');
          }}
        >
          {t(`budget.${kind.key}.add`)}
        </button>
      </div>
      {problem !== null && <p role="alert">{t(`budget.problem.${problem}`)}</p>}
      {editing !== null && (
        <RowForm
          key={editing === 'new' ? 'new' : editing.id}
          kind={kind}
          row={editing === 'new' ? null : editing}
          year={year}
          currency={currency}
          suggestions={suggestions}
          sending={sending}
          onSave={save}
          onCancel={() => setEditing(null)}
        />
      )}
      {rows === null && <p role="status">{t('budget.loading')}</p>}
      {rows?.kind === 'failed' && (
        <>
          <p role="alert">{t(`budget.problem.${rows.problem}`)}</p>
          <button type="button" onClick={() => void reload()}>
            {t('budget.retry')}
          </button>
        </>
      )}
      {rows?.kind === 'loaded' && rows.value.length === 0 && (
        <p>{t(`budget.${kind.key}.none`, { year })}</p>
      )}
      {rows?.kind === 'loaded' && rows.value.length > 0 && (
        <table className="budget-rows">
          <thead>
            <tr>
              {kind.columns.map((column) => (
                <th key={column} scope="col">
                  {t(`budget.${kind.key}.column.${column}`)}
                </th>
              ))}
              <th scope="col">
                <span className="visually-hidden">{t('budget.actions')}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.value.map((row) => (
              <tr key={row.id}>
                {kind.cells(row).map((cell, index) => {
                  const column = kind.columns[index] ?? '';
                  return <td key={column}>{show(cell, column)}</td>;
                })}
                <td>
                  <button
                    type="button"
                    aria-label={t('budget.edit', { name: kind.name(row) })}
                    onClick={() => {
                      setProblem(null);
                      setEditing(row);
                    }}
                  >
                    {t('budget.editShort')}
                  </button>{' '}
                  <button
                    type="button"
                    aria-label={t('budget.delete', { name: kind.name(row) })}
                    onClick={() => void run(() => kind.api.remove(row.id), false)}
                  >
                    {t('budget.deleteShort')}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

interface RowFormProps<Row extends { id: string }, Fields> {
  kind: RowKind<Row, Fields>;
  row: Row | null;
  year: number;
  currency: string;
  suggestions: readonly string[];
  sending: boolean;
  onSave: (row: Row | null, body: Fields) => void;
  onCancel: () => void;
}

function RowForm<Row extends { id: string }, Fields>({
  kind,
  row,
  year,
  currency,
  suggestions,
  sending,
  onSave,
  onCancel,
}: RowFormProps<Row, Fields>) {
  const { t } = useTranslation();
  const headingId = useId();
  const suggestionsId = useId();
  const [values, setValues] = useState<Values>(() => kind.values(row, year, localDay(new Date())));
  const value = (name: string) => values[name] ?? '';
  const cents = (name: string) => parseCents(value(name), MAX_CENTS);
  const money = kind.fields.filter((field) => field.type === 'money');
  // Typed but unreadable: said as soon as typed. Blank (spaces pass `required`): said on submit.
  const unreadable = money.some((field) => Number.isNaN(cents(field.name)));
  const [blank, setBlank] = useState(false);
  const badAmount = unreadable || blank;

  function submit(event: FormEvent) {
    event.preventDefault();
    const missing = money.some((field) => cents(field.name) === null);
    setBlank(missing);
    if (unreadable || missing) return;
    onSave(
      row,
      kind.body(value, (name) => cents(name) ?? 0, year),
    );
  }

  const input = (field: Field) => {
    const common = {
      value: value(field.name),
      required: field.optional !== true,
      onChange: (event: { target: { value: string } }) => {
        setBlank(false);
        setValues({ ...values, [field.name]: event.target.value });
      },
    };
    switch (field.type) {
      case 'choice':
        return (
          <select {...common}>
            {(field.choices ?? []).map((choice) => (
              <option key={choice} value={choice}>
                {t(`budget.${kind.key}.${field.name}.${choice}`)}
              </option>
            ))}
          </select>
        );
      case 'money':
        return (
          <input {...common} inputMode="decimal" aria-invalid={Number.isNaN(cents(field.name))} />
        );
      case 'seats':
        return <input {...common} type="number" min={1} max={100000} step={1} />;
      case 'date':
        // A renewal may fall in another year, within the API's; an expense's day is in the year.
        return field.optional === true ? (
          <input {...common} type="date" min="2000-01-01" max="2100-12-31" />
        ) : (
          <input {...common} type="date" min={`${year}-01-01`} max={`${year}-12-31`} />
        );
      case 'month':
        return <input {...common} type="month" min={`${year}-01`} max={`${year}-12`} />;
      case 'text':
        return (
          <input
            {...common}
            maxLength={field.maxLength}
            list={field.suggest === true ? suggestionsId : undefined}
          />
        );
    }
  };

  return (
    <form className="budget-form" aria-labelledby={headingId} onSubmit={submit}>
      <h4 id={headingId}>{t(`budget.${kind.key}.${row === null ? 'new' : 'editTitle'}`)}</h4>
      {kind.fields.map((field) => (
        <label key={field.name}>
          {t(`budget.${kind.key}.field.${field.name}`, { currency })}
          {input(field)}
        </label>
      ))}
      {kind.fields.some((field) => field.suggest === true) && (
        <datalist id={suggestionsId}>
          {suggestions.map((suggestion) => (
            <option key={suggestion} value={suggestion} />
          ))}
        </datalist>
      )}
      {badAmount && <p role="alert">{t('budget.badAmount')}</p>}
      <div className="budget-form-actions">
        <button type="submit" disabled={sending}>
          {t('budget.save')}
        </button>
        <button type="button" onClick={onCancel}>
          {t('budget.cancel')}
        </button>
      </div>
    </form>
  );
}
