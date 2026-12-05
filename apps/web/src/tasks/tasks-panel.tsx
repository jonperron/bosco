import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import { loadPeople } from '../people/people-api';
import type { Person, Problem } from '../people/people-api';
import { addDays, localDay, weekDays, weekStart } from './dates';
import TaskForm from './task-form';
import TaskRow from './task-row';
import {
  createTask,
  deleteTask,
  loadOverdue,
  loadRange,
  loadUndated,
  moveTo,
  onTasksChange,
  updateTask,
} from './tasks-api';
import type { Slot, Task, TaskFields, TaskList } from './tasks-api';
import WeekCalendar, { dropTarget } from './week-calendar';

interface Lists {
  week: TaskList;
  undated: TaskList;
  overdue: TaskList;
}

const failure = (lists: Lists): Problem | null =>
  [lists.week, lists.undated, lists.overdue].find((list) => list.kind === 'failed')?.problem ??
  null;

/** The Tasks screen: quick add, the week calendar, the undated and the overdue tasks. */
export default function TasksPanel() {
  const { t, i18n } = useTranslation();
  const headingId = useId();
  const undatedId = useId();
  const overdueId = useId();
  const today = localDay(new Date());
  const [monday, setMonday] = useState(() => weekStart(today));
  const [lists, setLists] = useState<Lists | null>(null);
  const [people, setPeople] = useState<Person[]>([]);
  const [peopleProblem, setPeopleProblem] = useState<Problem | null>(null);
  const [editing, setEditing] = useState<Task | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [title, setTitle] = useState('');
  const [dueDate, setDueDate] = useState('');

  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const current = ++latestLoad.current;
    const [week, undated, overdue] = await Promise.all([
      loadRange(monday, addDays(monday, 6)),
      loadUndated(),
      loadOverdue(addDays(today, -1)),
    ]);
    if (current === latestLoad.current) setLists({ week, undated, overdue });
  }, [monday, today]);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  useEffect(() => onTasksChange(() => void reload()), [reload]);

  // The edit form's person choices; a failed load says so in the form, the tasks still show.
  const latestPeople = useRef(0);
  const reloadPeople = useCallback(async () => {
    const current = ++latestPeople.current;
    const loaded = await loadPeople();
    if (current !== latestPeople.current) return;
    setPeople(loaded.kind === 'loaded' ? loaded.people : []);
    setPeopleProblem(loaded.kind === 'loaded' ? null : loaded.problem);
  }, []);

  useEffect(() => {
    void reloadPeople();
    return () => {
      latestPeople.current += 1;
    };
  }, [reloadPeople]);

  const allTasks = lists === null ? [] : [lists.week, lists.undated, lists.overdue];
  const findTask = (id: string) =>
    allTasks
      .flatMap((list) => (list.kind === 'loaded' ? list.tasks : []))
      .find((task) => task.id === id);

  const personLabel = (task: Task) =>
    task.personId ? (task.personName ?? t('tasks.formerReport')) : null;

  async function run(change: () => Promise<Problem | null>): Promise<boolean> {
    const failed = await change();
    setProblem(failed);
    // A success reloads through onTasksChange; a failure may come from a stale list.
    if (failed !== null) await reload();
    return failed === null;
  }

  async function quickAdd(event: FormEvent) {
    event.preventDefault();
    const fields: TaskFields = { title, ...(dueDate === '' ? {} : { dueDate }) };
    if (await run(() => createTask(fields))) {
      setTitle('');
      setDueDate('');
    }
  }

  function move(taskId: string, slot: Slot) {
    const task = findTask(taskId);
    if (task !== undefined) void run(() => updateTask(task.id, moveTo(task, slot)));
  }

  async function save(task: Task, fields: TaskFields) {
    if (await run(() => updateTask(task.id, fields))) setEditing(null);
  }

  async function remove(task: Task) {
    if (await run(() => deleteTask(task.id))) setEditing(null);
  }

  const rows = (list: TaskList, showDate: boolean, none: string) => {
    if (list.kind === 'failed') return null;
    if (list.tasks.length === 0) return <p>{none}</p>;
    return (
      <ul className="task-list">
        {list.tasks.map((task) => (
          <TaskRow
            key={task.id}
            task={task}
            personLabel={personLabel(task)}
            showDate={showDate}
            onToggle={(each, done) => void run(() => updateTask(each.id, { done }))}
            onEdit={setEditing}
          />
        ))}
      </ul>
    );
  };

  const weekLabel = new Intl.DateTimeFormat(i18n.language, {
    dateStyle: 'medium',
    timeZone: 'UTC',
  }).format(new Date(`${monday}T00:00:00Z`));
  const loadProblem = lists === null ? null : failure(lists);

  return (
    <section id="tasks" aria-labelledby={headingId}>
      <h2 id={headingId}>{t('tasks.title')}</h2>
      <form className="task-quick-add" aria-label={t('tasks.quickAdd.label')} onSubmit={quickAdd}>
        <label>
          {t('tasks.quickAdd.title')}
          <input
            value={title}
            onChange={(event) => setTitle(event.target.value)}
            required
            maxLength={200}
          />
        </label>
        <label>
          {t('tasks.quickAdd.date')}
          <input type="date" value={dueDate} onChange={(event) => setDueDate(event.target.value)} />
        </label>
        <button type="submit">{t('tasks.quickAdd.submit')}</button>
      </form>
      {problem !== null && <p role="alert">{t(`tasks.problem.${problem}`)}</p>}
      {lists === null && <p role="status">{t('tasks.loading')}</p>}
      {loadProblem !== null && (
        <>
          <p role="alert">{t(`tasks.problem.${loadProblem}`)}</p>
          <button type="button" onClick={() => void reload()}>
            {t('tasks.retry')}
          </button>
        </>
      )}
      {editing !== null && peopleProblem !== null && (
        <>
          <p role="alert">
            {t('tasks.peopleFailed', { reason: t(`people.problem.${peopleProblem}`) })}
          </p>
          <button type="button" onClick={() => void reloadPeople()}>
            {t('tasks.retry')}
          </button>
        </>
      )}
      {editing !== null && (
        <TaskForm
          key={editing.id}
          task={editing}
          people={people}
          onSave={(fields) => void save(editing, fields)}
          onDelete={() => void remove(editing)}
          onCancel={() => setEditing(null)}
        />
      )}
      <div className="card-head">
        <h3>{t('tasks.week.label', { date: weekLabel })}</h3>
        <div className="task-week-nav">
          <button type="button" onClick={() => setMonday(addDays(monday, -7))}>
            {t('tasks.week.previous')}
          </button>
          <button type="button" onClick={() => setMonday(weekStart(today))}>
            {t('tasks.week.current')}
          </button>
          <button type="button" onClick={() => setMonday(addDays(monday, 7))}>
            {t('tasks.week.next')}
          </button>
        </div>
      </div>
      {lists?.week.kind === 'loaded' && (
        <WeekCalendar
          label={t('tasks.week.label', { date: weekLabel })}
          days={weekDays(monday)}
          tasks={lists.week.tasks}
          onEdit={setEditing}
          onMove={move}
        />
      )}
      <div className="app-cards">
        <div
          aria-labelledby={undatedId}
          role="region"
          {...dropTarget({ dueDate: null, startTime: null }, move)}
        >
          <h3 id={undatedId}>{t('tasks.undated.title')}</h3>
          {lists !== null && rows(lists.undated, false, t('tasks.undated.none'))}
        </div>
        <div aria-labelledby={overdueId} role="region">
          <h3 id={overdueId}>{t('tasks.overdue.title')}</h3>
          {lists !== null && rows(lists.overdue, true, t('tasks.overdue.none'))}
        </div>
      </div>
    </section>
  );
}
