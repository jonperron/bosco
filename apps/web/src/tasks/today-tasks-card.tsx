import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { Problem } from '../people/people-api';
import { localDay } from './dates';
import TaskRow from './task-row';
import { loadRange, onTasksChange, updateTask } from './tasks-api';
import type { Task, TaskList } from './tasks-api';

/** The home page card of the tasks module: today's tasks, how many are done, done toggles. */
export default function TodayTasksCard() {
  const { t } = useTranslation();
  const headingId = useId();
  const [load, setLoad] = useState<TaskList | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);

  // Only the latest load may land: a late answer of an older one is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const current = ++latestLoad.current;
    const today = localDay(new Date());
    const loaded = await loadRange(today, today);
    if (current === latestLoad.current) setLoad(loaded);
  }, []);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  useEffect(() => onTasksChange(() => void reload()), [reload]);

  async function toggle(task: Task, done: boolean) {
    const failed = await updateTask(task.id, { done });
    setProblem(failed);
    // A success reloads through onTasksChange; a failure may come from a stale list.
    if (failed !== null) await reload();
  }

  const tasks = load?.kind === 'loaded' ? load.tasks : null;
  return (
    <section aria-labelledby={headingId}>
      <header className="card-head">
        <h2 id={headingId}>{t('tasks.today.title')}</h2>
        {tasks !== null && (
          <span>
            {t('tasks.today.count', {
              done: tasks.filter((task) => task.doneAt).length,
              count: tasks.length,
            })}
          </span>
        )}
        <a href="#tasks">{t('tasks.today.all')}</a>
      </header>
      {problem !== null && <p role="alert">{t(`tasks.problem.${problem}`)}</p>}
      {load === null && <p role="status">{t('tasks.loading')}</p>}
      {load?.kind === 'failed' && (
        <>
          <p role="alert">{t(`tasks.problem.${load.problem}`)}</p>
          <button type="button" onClick={() => void reload()}>
            {t('tasks.retry')}
          </button>
        </>
      )}
      {tasks !== null && tasks.length === 0 && <p>{t('tasks.today.none')}</p>}
      {tasks !== null && tasks.length > 0 && (
        <ul className="task-list">
          {tasks.map((task) => (
            <TaskRow
              key={task.id}
              task={task}
              personLabel={null}
              onToggle={(each, done) => void toggle(each, done)}
            />
          ))}
        </ul>
      )}
    </section>
  );
}
