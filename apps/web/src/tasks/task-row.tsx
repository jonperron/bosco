import { useTranslation } from 'react-i18next';

import { useFormatDay } from '../career/use-format-date';
import type { Task } from './tasks-api';
import { dragSource } from './week-calendar';

interface TaskRowProps {
  task: Task;
  /** Who the task is about, already resolved ("former report" once handed over). */
  personLabel: string | null;
  onToggle: (task: Task, done: boolean) => void;
  /** Opens the edit form; no edit button without it. */
  onEdit?: (task: Task) => void;
  showDate?: boolean;
}

/** One task in a list: its done checkbox, its title, when, and for whom. */
export default function TaskRow({ task, personLabel, onToggle, onEdit, showDate }: TaskRowProps) {
  const { t } = useTranslation();
  const formatDay = useFormatDay();
  const when = [
    showDate && task.dueDate ? formatDay(task.dueDate) : '',
    task.startTime ?? '',
  ].filter((part) => part !== '');
  return (
    <li
      className={task.doneAt ? 'task-row task-done' : 'task-row'}
      {...(onEdit === undefined ? {} : dragSource(task))}
    >
      <label>
        <input
          type="checkbox"
          checked={Boolean(task.doneAt)}
          onChange={(event) => onToggle(task, event.target.checked)}
        />
        {task.title}
      </label>
      {when.length > 0 && <span className="task-meta">{when.join(' · ')}</span>}
      {personLabel !== null && <span className="task-meta">{personLabel}</span>}
      {onEdit !== undefined && (
        <button
          type="button"
          aria-label={t('tasks.edit', { title: task.title })}
          onClick={() => onEdit(task)}
        >
          {t('tasks.editShort')}
        </button>
      )}
    </li>
  );
}
