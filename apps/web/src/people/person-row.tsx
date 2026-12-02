import { useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import ObjectivesTab from '../career/objectives-tab';
import OneOnOnesTab from '../career/one-on-ones-tab';
import ProfileSection from '../career/profile-section';
import TrainingTab from '../career/training-tab';
import { initialsOf } from '../initials';
import NotesPanel from '../notes/notes-panel';
import EraseConfirm from './erase-confirm';
import HandoverForm from './handover-form';
import { erasePerson, handOverPerson, updatePerson } from './people-api';
import type { EraseFailure, Person, PersonFields, Problem } from './people-api';
import PersonForm from './person-form';
import { ExportStatus, usePersonExport } from './use-person-export';

interface PersonRowProps {
  person: Person;
  /** The career module is enabled: the row offers the person's 1:1s. */
  careerEnabled: boolean;
  /** A write starts: the panel drops its stale notice. */
  onAttempt: () => void;
  /** Reloads the list after a write succeeded. */
  onChanged: () => Promise<void>;
  /** The person is no longer mine (handed over or erased): the panel announces it and reloads. */
  onGone: (notice: string) => Promise<void>;
  /** The example-notes module runs: offer the person's 1:1 notes. */
  notesEnabled?: boolean;
}

/** One person I manage, with the edit, hand-over, export and erase actions. */
export default function PersonRow({
  person,
  careerEnabled,
  onAttempt,
  onChanged,
  onGone,
  notesEnabled = false,
}: PersonRowProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<
    'edit' | 'handover' | 'erase' | 'oneOnOnes' | 'objectives' | 'training' | 'profile' | null
  >(null);
  const [notesOpen, setNotesOpen] = useState(false);
  // While a write is in flight its form stays open: closing it would hide a change still landing.
  const [pending, setPending] = useState(false);
  const [exported, runExport] = usePersonExport();
  const editButton = useRef<HTMLButtonElement>(null);
  const handoverButton = useRef<HTMLButtonElement>(null);
  const eraseButton = useRef<HTMLButtonElement>(null);
  const oneOnOnesButton = useRef<HTMLButtonElement>(null);
  const objectivesButton = useRef<HTMLButtonElement>(null);
  const trainingButton = useRef<HTMLButtonElement>(null);
  const profileButton = useRef<HTMLButtonElement>(null);
  const [moreOpen, setMoreOpen] = useState(false);
  const moreButton = useRef<HTMLButtonElement>(null);
  const moreId = useId();
  const name = person.displayName;

  // The form is gone: give keyboard focus back to the button that opened it.
  const close = () => {
    const opener = {
      edit: editButton,
      handover: handoverButton,
      erase: eraseButton,
      oneOnOnes: oneOnOnesButton,
      objectives: objectivesButton,
      training: trainingButton,
      profile: profileButton,
    }[open ?? 'edit'];
    setOpen(null);
    // The opener sits in the "More actions" menu, closed meanwhile: its toggle takes focus.
    const target = opener.current?.closest('[hidden]') ? moreButton : opener;
    target.current?.focus();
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
    if (problem === null) await onGone(t('people.handover.done', { name }));
    else if (problem === 'notFound') await onChanged();
    return problem;
  };

  const exportData = async () => {
    if ((await runExport(person.id, name)) === 'notFound') await onChanged();
  };

  const erase = async (): Promise<EraseFailure | null> => {
    onAttempt();
    setPending(true);
    const failure = await erasePerson(person.id);
    setPending(false);
    if (failure === null) await onGone(t('people.erase.done', { name }));
    else if (failure.problem === 'notFound') await onChanged();
    return failure;
  };

  return (
    <li>
      <span className="row-avatar" aria-hidden="true">
        {initialsOf(name)}
      </span>
      <span className="row-who">
        <span className="row-name">{name}</span>
        <span className="row-sub">{person.email}</span>
      </span>
      <span className="row-actions">
        {careerEnabled && (
          <>
            <button
              ref={oneOnOnesButton}
              type="button"
              aria-expanded={open === 'oneOnOnes'}
              aria-label={t('career.open', { name })}
              onClick={() => setOpen(open === 'oneOnOnes' ? null : 'oneOnOnes')}
            >
              {t('career.button')}
            </button>
            <button
              ref={objectivesButton}
              type="button"
              aria-expanded={open === 'objectives'}
              aria-label={t('career.objectives.open', { name })}
              onClick={() => setOpen(open === 'objectives' ? null : 'objectives')}
            >
              {t('career.objectives.button')}
            </button>
            <button
              ref={trainingButton}
              type="button"
              aria-expanded={open === 'training'}
              aria-label={t('career.training.open', { name })}
              onClick={() => setOpen(open === 'training' ? null : 'training')}
            >
              {t('career.training.button')}
            </button>
            <button
              ref={profileButton}
              type="button"
              aria-expanded={open === 'profile'}
              aria-label={t('career.profile.open', { name })}
              onClick={() => setOpen(open === 'profile' ? null : 'profile')}
            >
              {t('career.profile.button')}
            </button>
          </>
        )}
        <button
          ref={editButton}
          type="button"
          disabled={pending}
          aria-expanded={open === 'edit'}
          aria-label={t('people.edit.open', { name })}
          onClick={() => setOpen(open === 'edit' ? null : 'edit')}
        >
          {t('people.edit.button')}
        </button>
        <button
          ref={moreButton}
          type="button"
          className="row-more-toggle"
          aria-expanded={moreOpen}
          aria-controls={moreId}
          aria-label={t('people.more', { name })}
          onClick={() => setMoreOpen(!moreOpen)}
        >
          <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
            <circle cx="5" cy="12" r="2" />
            <circle cx="12" cy="12" r="2" />
            <circle cx="19" cy="12" r="2" />
          </svg>
        </button>
      </span>
      <div id={moreId} className="row-more" hidden={!moreOpen}>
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
        <button
          type="button"
          disabled={exported === 'pending'}
          aria-label={t('people.export.open', { name })}
          onClick={() => void exportData()}
        >
          {t('people.export.button')}
        </button>
        {notesEnabled && (
          <button
            type="button"
            aria-expanded={notesOpen}
            aria-label={t('notes.open', { name })}
            onClick={() => setNotesOpen(!notesOpen)}
          >
            {t('notes.button')}
          </button>
        )}
        <button
          ref={eraseButton}
          type="button"
          className="row-danger"
          disabled={pending}
          aria-expanded={open === 'erase'}
          aria-label={t('people.erase.open', { name })}
          onClick={() => setOpen(open === 'erase' ? null : 'erase')}
        >
          {t('people.erase.button')}
        </button>
      </div>
      <ExportStatus state={exported} name={name} />
      {open === 'erase' && (
        <EraseConfirm
          title={t('people.erase.title', { name })}
          warning={t('people.erase.warning', { name })}
          confirmLabel={t('people.erase.confirm')}
          action="erase"
          onConfirm={erase}
          onCancel={close}
        />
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
      {open === 'objectives' && careerEnabled && <ObjectivesTab personId={person.id} name={name} />}
      {open === 'training' && careerEnabled && <TrainingTab personId={person.id} name={name} />}
      {open === 'profile' && careerEnabled && (
        <ProfileSection
          personId={person.id}
          name={name}
          onOpenObjectives={() => {
            setOpen('objectives');
            objectivesButton.current?.focus(); // the section and its button are about to unmount
          }}
          onOpenTraining={() => {
            setOpen('training');
            trainingButton.current?.focus(); // the section and its button are about to unmount
          }}
        />
      )}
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
