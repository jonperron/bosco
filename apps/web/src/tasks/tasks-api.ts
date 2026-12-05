import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { problemFor, write } from '../people/people-api';
import type { Problem } from '../people/people-api';

type TasksPath = ApiPaths['/api/modules/tasks/tasks'];
export type Task = TasksPath['get']['responses'][200]['content']['application/json'][number];
export type TaskFields = TasksPath['post']['requestBody']['content']['application/json'];

export type TaskList = { kind: 'loaded'; tasks: Task[] } | { kind: 'failed'; problem: Problem };

/** Where a task sits: a day and a time, a day only (all day), or no day at all. */
export interface Slot {
  dueDate: string | null;
  startTime: string | null;
}

// shortcut: the overdue list reads every dated task up to yesterday, done ones included, and
// filters on the client; add a server-side filter if a manager's history gets large.
const FIRST_DAY = '1970-01-01';

async function list(query: { from: string; to: string } | { undated: 'true' }): Promise<TaskList> {
  try {
    const { data, response } = await apiClient.GET('/api/modules/tasks/tasks', {
      params: { query },
    });
    if (data !== undefined) return { kind: 'loaded', tasks: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', problem: 'failed' };
  }
}

/** The dated tasks from `from` to `to`, both days included. */
export function loadRange(from: string, to: string): Promise<TaskList> {
  return list({ from, to });
}

export function loadUndated(): Promise<TaskList> {
  return list({ undated: 'true' });
}

/** The open tasks dated before `today`. */
export async function loadOverdue(yesterday: string): Promise<TaskList> {
  const loaded = await list({ from: FIRST_DAY, to: yesterday });
  if (loaded.kind === 'failed') return loaded;
  return { kind: 'loaded', tasks: loaded.tasks.filter((task) => !task.doneAt) };
}

// Every screen showing tasks (the home card, the Tasks screen) reloads after any write.
const changes = new EventTarget();

/** Calls `listener` after each successful task write; returns the unsubscribe. */
export function onTasksChange(listener: () => void): () => void {
  changes.addEventListener('change', listener);
  return () => changes.removeEventListener('change', listener);
}

async function change(call: () => Promise<{ response: Response }>): Promise<Problem | null> {
  const failed = await write(call);
  if (failed === null) changes.dispatchEvent(new Event('change'));
  return failed;
}

export function createTask(body: TaskFields): Promise<Problem | null> {
  return change(() => apiClient.POST('/api/modules/tasks/tasks', { body }));
}

export function updateTask(id: string, body: TaskFields): Promise<Problem | null> {
  return change(() =>
    apiClient.PATCH('/api/modules/tasks/tasks/{id}', { params: { path: { id } }, body }),
  );
}

export function deleteTask(id: string): Promise<Problem | null> {
  return change(() =>
    apiClient.DELETE('/api/modules/tasks/tasks/{id}', { params: { path: { id } } }),
  );
}

/** The change that moves `task` to `slot`: a time keeps its duration, no time drops it. */
export function moveTo(task: Task, slot: Slot): TaskFields {
  if (slot.dueDate === null) return { dueDate: null, startTime: null, durationMinutes: null };
  if (slot.startTime === null) {
    return { dueDate: slot.dueDate, startTime: null, durationMinutes: null };
  }
  return {
    dueDate: slot.dueDate,
    startTime: slot.startTime,
    durationMinutes: task.durationMinutes ?? null,
  };
}
