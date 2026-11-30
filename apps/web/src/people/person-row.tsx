import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import OneOnOnesTab from '../career/one-on-ones-tab';
import NotesPanel from '../notes/notes-panel';
import HandoverForm from './handover-form';
import { handOverPerson, updatePerson } from './people-api';
import type { Person, PersonFields, Problem } from './people-api';
import PersonForm from './person-form';

interface PersonRowProps {
  person: Person;
  /** The career module is enabled: the row offers the person's 1:1s. */
  careerEnabled: boolean;
  /** A write starts: the panel drops its stale notice. */
  onAttempt: () => void;
  /** Reloads the list after a write succeeded. */
  onChanged: () => Promise<void>;
  /** The person is no longer mine: the panel announces it and reloads. */
  onHandedOver: (name: string) => Promise<void>;
  /** The example-notes module runs: offer the person's 1:1 notes. */
  notesEnabled?: boolean;
}

/** One person I manage, with the edit and hand-over actions. */
export default function PersonRow({
  person,
  careerEnabled,
  onAttempt,
  onChanged,
  onHandedOver,
  notesEnabled = false,
}: PersonRowProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<'edit' | 'handover' | 'oneOnOnes' | null>(null);
  const [notesOpen, setNotesOpen] = useState(false);
  // While a write is in flight its form stays open: closing it would hide a change still landing.
  const [pending, setPending] = useState(false);
  const editButton = useRef<HTMLButtonElement>(null);
  const handoverButton = useRef<HTMLButtonElement>(null);
  const oneOnOnesButton = useRef<HTMLButtonElement>(null);
  const name = person.displayName;

  // The form is gone: give keyboard focus back to the button that opened it.
  const close = () => {
    const opener = { edit: editButton, handover: handoverButton, oneOnOnes: oneOnOnesButton }[
      open ?? 'edit'
    ];
    setOpen(null);
    opener.current?.focus();
  };

  const saveEdit = async (fields: PersonFields): Promise<Problem | null> => {
    onAttempt();
    setPending(true);
    const changed: Partial<PersonFields> = {
      ...(fields.displayName !== person.displayName && { displayName: fields.displayName }),
      ...(fields.email !== person.email && { email: fields.email }),
    };
    const problem =
      Object.keys(changed).length === 0 ? null : await updatePerson(person.id, changed);
    setPending(false);
    if (problem === null) close();
    // A 404 means the row is stale (handed over elsewhere): reload to drop it.
    if (problem === null || problem === 'notFound') await onChanged();
    return problem;
  };

  const handOver = async (toManagerEmail: string): Promise<Problem | null> => {
    onAttempt();
    setPending(true);
    const problem = await handOverPerson(person.id, toManagerEmail);
    setPending(false);
    if (problem === null) await onHandedOver(name);
    else if (problem === 'notFound') await onChanged();
    return problem;
  };

  return (
    <li>
      <span>
        {name} ({person.email})
      </span>{' '}
      <button
        ref={editButton}
        type="button"
        disabled={pending}
        aria-expanded={open === 'edit'}
        aria-label={t('people.edit.open', { name })}
        onClick={() => setOpen(open === 'edit' ? null : 'edit')}
      >
        {t('people.edit.button')}
      </button>{' '}
      <button
        ref={handoverButton}
        type="button"
        disabled={pending}
        aria-expanded={open === 'handover'}
        aria-label={t('people.handover.open', { name })}
        onClick={() => setOpen(open === 'handover' ? null : 'handover')}
      >
        {t('people.handover.button')}
      </button>
      {careerEnabled && (
        <>
          {' '}
          <button
            ref={oneOnOnesButton}
            type="button"
            aria-expanded={open === 'oneOnOnes'}
            aria-label={t('career.open', { name })}
            onClick={() => setOpen(open === 'oneOnOnes' ? null : 'oneOnOnes')}
          >
            {t('career.button')}
          </button>
        </>
      )}
      {notesEnabled && (
        <>
          {' '}
          <button
            type="button"
            aria-expanded={notesOpen}
            aria-label={t('notes.open', { name })}
            onClick={() => setNotesOpen(!notesOpen)}
          >
            {t('notes.button')}
          </button>
        </>
      )}
      {open === 'edit' && (
        <PersonForm
          action="edit"
          label={t('people.edit.open', { name })}
          initial={{ displayName: person.displayName, email: person.email }}
          onSubmit={saveEdit}
          onCancel={close}
        />
      )}
      {open === 'oneOnOnes' && careerEnabled && <OneOnOnesTab personId={person.id} name={name} />}
      {open === 'handover' && (
        <HandoverForm
          label={t('people.handover.open', { name })}
          onSubmit={handOver}
          onCancel={close}
        />
      )}
      {notesEnabled && notesOpen && <NotesPanel personId={person.id} name={name} />}
    </li>
  );
}
