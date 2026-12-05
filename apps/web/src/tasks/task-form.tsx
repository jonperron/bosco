import { useId, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { Person } from '../people/people-api';
import { START_TIMES } from './dates';
import type { Task, TaskFields } from './tasks-api';

interface TaskFormProps {
  task: Task;
  /** The people I manage now; a linked person missing from it is a former report. */
  people: Person[];
  onSave: (fields: TaskFields) => void;
  onDelete: () => void;
  onCancel: () => void;
}

/** Edits a task, its day and time included: the keyboard way to move it in the calendar. */
export default function TaskForm({ task, people, onSave, onDelete, onCancel }: TaskFormProps) {
  const { t } = useTranslation();
  const headingId = useId();
  const [title, setTitle] = useState(task.title);
  const [notes, setNotes] = useState(task.notes);
  const [dueDate, setDueDate] = useState(task.dueDate ?? '');
  const [startTime, setStartTime] = useState(task.startTime ?? '');
  const [duration, setDuration] = useState(String(task.durationMinutes ?? ''));
  const [personId, setPersonId] = useState(task.personId ?? '');
  const [done, setDone] = useState(Boolean(task.doneAt));
  const formerReport = personId !== '' && !people.some((person) => person.id === personId);

  function submit(event: FormEvent) {
    event.preventDefault();
    // A time needs a day and a duration needs a time: clearing one clears what depends on it.
    const day = dueDate === '' ? null : dueDate;
    const time = day === null || startTime === '' ? null : startTime;
    const person = personId === '' ? null : personId;
    const minutes = time === null || duration === '' ? null : Number(duration);
    const scheduleChanged =
      day !== (task.dueDate ?? null) ||
      time !== (task.startTime ?? null) ||
      minutes !== (task.durationMinutes ?? null);
    // Only what changed goes out, so a save from a stale form keeps other edits; the schedule
    // goes as a whole since its rules tie the three fields together.
    onSave({
      ...(title === task.title ? {} : { title }),
      ...(notes === task.notes ? {} : { notes }),
      ...(scheduleChanged ? { dueDate: day, startTime: time, durationMinutes: minutes } : {}),
      ...(person === (task.personId ?? null) ? {} : { personId: person }),
      ...(done === Boolean(task.doneAt) ? {} : { done }),
    });
  }

  return (
    <form className="task-form" aria-labelledby={headingId} onSubmit={submit}>
      <h3 id={headingId}>{t('tasks.form.title')}</h3>
      <label>
        {t('tasks.form.name')}
        <input
          value={title}
          onChange={(event) => setTitle(event.target.value)}
          required
          maxLength={200}
          autoFocus
        />
      </label>
      <label>
        {t('tasks.form.notes')}
        <textarea
          value={notes}
          onChange={(event) => setNotes(event.target.value)}
          maxLength={4000}
        />
      </label>
      <label>
        {t('tasks.form.date')}
        <input type="date" value={dueDate} onChange={(event) => setDueDate(event.target.value)} />
      </label>
      <label>
        {t('tasks.form.start')}
        <select
          value={startTime}
          disabled={dueDate === ''}
          onChange={(event) => setStartTime(event.target.value)}
        >
          <option value="">{t('tasks.form.noTime')}</option>
          {START_TIMES.map((time) => (
            <option key={time} value={time}>
              {time}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('tasks.form.duration')}
        <input
          type="number"
          min={15}
          max={1440}
          step={15}
          value={duration}
          disabled={dueDate === '' || startTime === ''}
          onChange={(event) => setDuration(event.target.value)}
        />
      </label>
      <label>
        {t('tasks.form.person')}
        <select value={personId} onChange={(event) => setPersonId(event.target.value)}>
          <option value="">{t('tasks.form.noPerson')}</option>
          {formerReport && <option value={personId}>{t('tasks.formerReport')}</option>}
          {people.map((person) => (
            <option key={person.id} value={person.id}>
              {person.displayName}
            </option>
          ))}
        </select>
      </label>
      <label>
        <input type="checkbox" checked={done} onChange={(event) => setDone(event.target.checked)} />
        {t('tasks.form.done')}
      </label>
      <div className="task-form-actions">
        <button type="submit">{t('tasks.form.save')}</button>
        <button type="button" onClick={onCancel}>
          {t('tasks.form.cancel')}
        </button>
        <button type="button" onClick={onDelete}>
          {t('tasks.form.delete')}
        </button>
      </div>
    </form>
  );
}
