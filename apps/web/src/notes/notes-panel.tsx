import { useCallback, useEffect, useId, useState, type FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { Problem } from '../people/people-api';
import ProblemMessage from '../people/problem-message';
import { addNote, loadNotes, type NoteList } from './notes-api';

interface NotesPanelProps {
  personId: string;
  name: string;
}

/** The 1:1 notes on one person I manage (example-notes module); archived ones are read-only. */
export default function NotesPanel({ personId, name }: NotesPanelProps) {
  const { t, i18n } = useTranslation();
  const textId = useId();
  const [list, setList] = useState<NoteList | null>(null);
  const [text, setText] = useState('');
  const [pending, setPending] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);

  const reload = useCallback(async () => {
    setList(await loadNotes(personId));
  }, [personId]);

  // A superseded answer (StrictMode runs the effect twice in dev) never wins the race.
  useEffect(() => {
    let active = true;
    void loadNotes(personId).then((loaded) => {
      if (active) setList(loaded);
    });
    return () => {
      active = false;
    };
  }, [personId]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    // Enter submits a form even while its button is disabled; a blank note is not a note.
    if (pending || text.trim() === '') return;
    setPending(true);
    const failed = await addNote(personId, text);
    setPending(false);
    setProblem(failed);
    if (failed === null) {
      setText('');
      await reload();
    }
  };

  const date = new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium' });
  return (
    <section aria-label={t('notes.title', { name })}>
      <h4>{t('notes.title', { name })}</h4>
      {list === null && <p role="status">{t('notes.list.loading')}</p>}
      {list?.kind === 'failed' && (
        <>
          <ProblemMessage scope="notes" action="list" problem={list.problem} />
          <button
            type="button"
            onClick={() => {
              setList(null);
              void reload();
            }}
          >
            {t('notes.list.retry')}
          </button>
        </>
      )}
      {list?.kind === 'loaded' &&
        (list.notes.length === 0 ? (
          <p>{t('notes.list.empty')}</p>
        ) : (
          <ul>
            {list.notes.map((note) => (
              <li key={note.id}>
                <time dateTime={note.createdAt}>{date.format(new Date(note.createdAt))}</time>
                {!note.mine && <> ({t('notes.byPrevious')})</>}
                {note.archived && <strong> {t('notes.archived')}</strong>}
                <p>{note.text}</p>
              </li>
            ))}
          </ul>
        ))}
      <form onSubmit={(event) => void submit(event)}>
        <label htmlFor={textId}>{t('notes.add.label')}</label>
        <textarea
          id={textId}
          required
          maxLength={10_000}
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
        <button type="submit" disabled={pending}>
          {t('notes.add.submit')}
        </button>
        {problem !== null && <ProblemMessage scope="notes" action="add" problem={problem} />}
      </form>
    </section>
  );
}
