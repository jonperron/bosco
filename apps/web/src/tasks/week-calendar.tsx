import type { DragEvent, ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

import { hourOf } from './dates';
import type { Slot, Task } from './tasks-api';

/** The hours always shown; a task outside them stretches the grid to its hour. */
const FIRST_HOUR = 8;
const LAST_HOUR = 18;

interface WeekCalendarProps {
  /** The table's accessible name, the week it shows. */
  label: string;
  days: string[];
  tasks: Task[];
  onEdit: (task: Task) => void;
  /** A task dropped on a slot; the edit form does the same from the keyboard. */
  onMove: (taskId: string, slot: Slot) => void;
}

const DRAG_TYPE = 'text/plain';

/** Makes a task draggable onto the calendar or the undated list. */
export function dragSource(task: Task) {
  return {
    draggable: true,
    onDragStart: (event: DragEvent) => event.dataTransfer.setData(DRAG_TYPE, task.id),
  };
}

/** Lets a task be dropped here: the browser refuses a drop unless dragover is cancelled. */
export function dropTarget(slot: Slot, onMove: WeekCalendarProps['onMove']) {
  return {
    onDragOver: (event: DragEvent) => event.preventDefault(),
    onDrop: (event: DragEvent) => {
      event.preventDefault();
      const taskId = event.dataTransfer.getData(DRAG_TYPE);
      if (taskId !== '') onMove(taskId, slot);
    },
  };
}

function TaskChip({ task, onEdit }: { task: Task; onEdit: (task: Task) => void }) {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      {...dragSource(task)}
      className={task.doneAt ? 'task-chip task-done' : 'task-chip'}
      aria-label={t('tasks.edit', { title: task.title })}
      onClick={() => onEdit(task)}
    >
      {task.startTime && <span className="task-meta">{task.startTime}</span>}
      {task.title}
    </button>
  );
}

/** The week: one column per day, an all-day row for dated tasks without a time, hour rows. */
export default function WeekCalendar({ label, days, tasks, onEdit, onMove }: WeekCalendarProps) {
  const { t, i18n } = useTranslation();
  const dayName = new Intl.DateTimeFormat(i18n.language, {
    weekday: 'short',
    day: 'numeric',
    timeZone: 'UTC',
  });
  const hours = tasks.flatMap((task) => (task.startTime ? [hourOf(task.startTime)] : []));
  const first = Math.min(FIRST_HOUR, ...hours);
  const last = Math.max(LAST_HOUR, ...hours);
  const hourRows = Array.from({ length: last - first + 1 }, (_, index) => first + index);

  const cell = (day: string, startTime: string | null, matches: (task: Task) => boolean) => {
    const chips: ReactNode[] = tasks
      .filter((task) => task.dueDate === day && matches(task))
      .map((task) => <TaskChip key={task.id} task={task} onEdit={onEdit} />);
    return (
      <td key={day} {...dropTarget({ dueDate: day, startTime }, onMove)}>
        {chips}
      </td>
    );
  };

  return (
    <div className="tasks-week">
      <table aria-label={label}>
        <thead>
          <tr>
            <th scope="col">
              <span className="visually-hidden">{t('tasks.week.time')}</span>
            </th>
            {days.map((day) => (
              <th key={day} scope="col">
                {dayName.format(new Date(`${day}T00:00:00Z`))}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          <tr>
            <th scope="row">{t('tasks.week.allDay')}</th>
            {days.map((day) => cell(day, null, (task) => !task.startTime))}
          </tr>
          {hourRows.map((hour) => {
            const label = `${String(hour).padStart(2, '0')}:00`;
            return (
              <tr key={hour}>
                <th scope="row">{label}</th>
                {days.map((day) =>
                  cell(day, label, (task) =>
                    task.startTime ? hourOf(task.startTime) === hour : false,
                  ),
                )}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
