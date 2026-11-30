import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import ItemForm from './item-form';
import {
  addActionItem,
  addAgendaItem,
  loadOneOnOne,
  removeAgendaItem,
  reorderAgenda,
  saveOneOnOne,
  setActionItemDone,
} from './one-on-ones-api';
import type { CareerProblem, Loaded, OneOnOne } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import { useFormatDate } from './use-format-date';

interface OneOnOneEditorProps {
  id: string;
  /** Shown read-only even when the API would accept changes (a past 1:1). */
  readOnly: boolean;
}

/** One 1:1: agenda, private notes, shared summary and action items; editable when current. */
export default function OneOnOneEditor({ id, readOnly }: OneOnOneEditorProps) {
  const { t } = useTranslation();
  const formatDate = useFormatDate();
  const [loaded, setLoaded] = useState<Loaded<OneOnOne> | null>(null);
  // The text fields are drafts: a reload after an item write must not discard what is typed.
  const [notes, setNotes] = useState('');
  const [summary, setSummary] = useState('');
  const [pending, setPending] = useState(false);
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [notice, setNotice] = useState('');
  const agendaList = useRef<HTMLOListElement>(null);
  const agendaHeading = useRef<HTMLHeadingElement>(null);
  const loadingStatus = useRef<HTMLParagraphElement>(null);
  const headingId = useId();

  // Only the latest load may set the 1:1: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  // The drafts start from the first load that succeeds, whichever it is: an empty draft saved
  // over the stored notes would erase them.
  const seeded = useRef(false);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const next = await loadOneOnOne(id);
    if (load !== latestLoad.current) return;
    setLoaded(next);
    if (next.kind === 'loaded' && !seeded.current) {
      seeded.current = true;
      setNotes(next.value.privateNotes);
      setSummary(next.value.sharedSummary);
    }
  }, [id]);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  // One write at a time, until the lists are reloaded: a click on stale ids would race it.
  // Each write replaces the last notice and alert.
  const run = async (write: () => Promise<CareerProblem | null>): Promise<CareerProblem | null> => {
    setNotice('');
    setProblem(null);
    setPending(true);
    const outcome = await write();
    await reload();
    setPending(false);
    return outcome;
  };

  const runAndShow = async (write: () => Promise<CareerProblem | null>) => {
    const outcome = await run(write);
    setProblem(outcome);
    return outcome;
  };

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const outcome = await runAndShow(() =>
      saveOneOnOne(id, { privateNotes: notes, sharedSummary: summary }),
    );
    if (outcome === null) setNotice(t('career.save.done'));
  };

  // A move disables its button while pending and moves its row: once the buttons are back,
  // focus returns to the moved item's same button, or another of its buttons at an end.
  const refocus = useRef<{ itemId: string; direction: 'up' | 'down' } | null>(null);
  useEffect(() => {
    if (pending || refocus.current === null) return;
    const { itemId, direction } = refocus.current;
    refocus.current = null;
    const row = agendaList.current?.querySelector(`[data-item="${itemId}"]`);
    const same = row?.querySelector<HTMLButtonElement>(`[data-direction="${direction}"]`);
    const fallback = row?.querySelector<HTMLButtonElement>('button:not(:disabled)');
    (same !== null && same?.disabled === false ? same : fallback)?.focus();
  }, [pending]);

  const move = async (itemIds: string[], itemId: string, direction: 'up' | 'down') => {
    const at = itemIds.indexOf(itemId);
    const to = direction === 'up' ? at - 1 : at + 1;
    const order = itemIds.map((current, index) =>
      index === at ? (itemIds[to] ?? current) : index === to ? itemId : current,
    );
    refocus.current = { itemId, direction };
    await runAndShow(() => reorderAgenda(id, order));
  };

  const remove = async (itemId: string) => {
    await runAndShow(() => removeAgendaItem(id, itemId));
    agendaHeading.current?.focus(); // the row, and its button, are gone
  };

  if (loaded === null || loaded.kind === 'failed') {
    return (
      <div className="one-on-one">
        <p role="status" ref={loadingStatus} tabIndex={-1}>
          {loaded === null ? t('career.oneOnOne.loading') : ''}
        </p>
        {loaded?.kind === 'failed' && (
          <>
            <CareerProblemMessage problem={loaded.problem} />
            <button
              type="button"
              onClick={() => {
                setLoaded(null);
                setProblem(null);
                setNotice('');
                loadingStatus.current?.focus(); // the button is about to unmount
                void reload();
              }}
            >
              {t('career.retry')}
            </button>
          </>
        )}
      </div>
    );
  }

  const oneOnOne = loaded.value;
  const editable = !readOnly && !oneOnOne.readOnly;
  const agendaIds = oneOnOne.agenda.map((item) => item.id);

  return (
    <div className="one-on-one" role="region" aria-labelledby={headingId}>
      <h4 id={headingId}>
        {t('career.oneOnOne.title', { date: formatDate(oneOnOne.scheduledAt) })}
      </h4>
      <p>
        {editable
          ? t('career.oneOnOne.encrypted')
          : oneOnOne.archivedAt === null
            ? t('career.oneOnOne.readOnly')
            : t('career.oneOnOne.archived', { date: formatDate(oneOnOne.archivedAt) })}
      </p>
      <p role="status">{notice}</p>
      {problem !== null && <CareerProblemMessage problem={problem} />}

      <h5 ref={agendaHeading} tabIndex={-1}>
        {t('career.agenda.title')}
      </h5>
      {oneOnOne.agenda.length === 0 ? (
        <p>{t('career.agenda.empty')}</p>
      ) : (
        <ol ref={agendaList} aria-label={t('career.agenda.title')}>
          {oneOnOne.agenda.map((item, index) => (
            <li key={item.id} data-item={item.id}>
              <span>{item.text}</span>
              {editable && (
                <>
                  {' '}
                  <button
                    type="button"
                    data-direction="up"
                    disabled={pending || index === 0}
                    aria-label={t('career.agenda.up', { text: item.text })}
                    onClick={() => void move(agendaIds, item.id, 'up')}
                  >
                    {t('career.agenda.upButton')}
                  </button>{' '}
                  <button
                    type="button"
                    data-direction="down"
                    disabled={pending || index === agendaIds.length - 1}
                    aria-label={t('career.agenda.down', { text: item.text })}
                    onClick={() => void move(agendaIds, item.id, 'down')}
                  >
                    {t('career.agenda.downButton')}
                  </button>{' '}
                  <button
                    type="button"
                    disabled={pending}
                    aria-label={t('career.agenda.remove', { text: item.text })}
                    onClick={() => void remove(item.id)}
                  >
                    {t('career.agenda.removeButton')}
                  </button>
                </>
              )}
            </li>
          ))}
        </ol>
      )}
      {editable && (
        <ItemForm
          list="agenda"
          disabled={pending}
          onSubmit={(text) => run(() => addAgendaItem(id, text))}
        />
      )}

      {editable ? (
        <form aria-label={t('career.save.label')} onSubmit={(event) => void save(event)}>
          <label>
            {t('career.notes')}
            <textarea
              maxLength={20_000}
              value={notes}
              onChange={(event) => setNotes(event.target.value)}
            />
          </label>
          <label>
            {t('career.summary')}
            <textarea
              maxLength={20_000}
              value={summary}
              onChange={(event) => setSummary(event.target.value)}
            />
          </label>
          <button type="submit" disabled={pending}>
            {t('career.save.submit')}
          </button>
        </form>
      ) : (
        <>
          <h5>{t('career.notes')}</h5>
          <p className="one-on-one-text">{oneOnOne.privateNotes || t('career.none')}</p>
          <h5>{t('career.summary')}</h5>
          <p className="one-on-one-text">{oneOnOne.sharedSummary || t('career.none')}</p>
        </>
      )}

      <h5>{t('career.actions.title')}</h5>
      {oneOnOne.actionItems.length === 0 ? (
        <p>{t('career.actions.empty')}</p>
      ) : (
        <ul aria-label={t('career.actions.title')}>
          {oneOnOne.actionItems.map((item) => (
            <li key={item.id}>
              <label>
                <input
                  type="checkbox"
                  checked={item.doneAt !== null}
                  disabled={!editable}
                  // Not disabled while a write is pending: that would drop keyboard focus.
                  aria-disabled={pending}
                  onChange={(event) => {
                    if (pending) return;
                    void runAndShow(() => setActionItemDone(id, item.id, event.target.checked));
                  }}
                />
                {item.text}
              </label>
            </li>
          ))}
        </ul>
      )}
      {editable && (
        <ItemForm
          list="actions"
          disabled={pending}
          onSubmit={(text) => run(() => addActionItem(id, text))}
        />
      )}
    </div>
  );
}
