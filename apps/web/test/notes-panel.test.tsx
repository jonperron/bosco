import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { i18n } from '../src/i18n';
import { loadEnabledModules } from '../src/modules-api';
import NotesPanel from '../src/notes/notes-panel';
import PersonPage from '../src/people/person-page';

interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}

const PERSON = '00000000-0000-4000-8000-000000000011';
const NOTES = '/api/modules/example-notes/people/{personId}/notes';
const active = {
  id: '00000000-0000-4000-8000-000000000021',
  text: 'Wants a mentor',
  createdAt: '2026-11-30T10:00:00.000Z',
  archived: false,
  mine: true,
};
const shared = {
  id: '00000000-0000-4000-8000-000000000022',
  text: 'Asked for a raise',
  createdAt: '2026-10-01T10:00:00.000Z',
  archived: true,
  mine: false,
};

const ok = (data: unknown, status = 200): Result => ({ data, response: { status, ok: true } });
const failed = (status: number): Result => ({ error: {}, response: { status, ok: false } });

const mocks = vi.hoisted(() => ({
  get: vi.fn<(path: string) => Promise<Result>>(),
  post: vi.fn<(path: string, init: unknown) => Promise<Result>>(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({ GET: mocks.get, POST: mocks.post, use: vi.fn() }),
}));

beforeEach(async () => {
  mocks.get.mockReset();
  mocks.post.mockReset();
  await i18n.changeLanguage('en');
});

afterEach(cleanup);

describe('NotesPanel', () => {
  it('shows loading, then the notes, archived ones marked read-only', async () => {
    mocks.get.mockResolvedValue(ok([shared, active]));
    render(<NotesPanel personId={PERSON} name="Sam" />);
    expect(screen.getByRole('status').textContent).toBe('Loading the notes…');
    expect(await screen.findByText('Wants a mentor')).toBeTruthy();
    expect(screen.getByText('Asked for a raise')).toBeTruthy();
    expect(screen.getAllByText('Archived, read-only')).toHaveLength(1);
    expect(screen.getByText(/by a previous manager/)).toBeTruthy();
    expect(mocks.get).toHaveBeenCalledWith(NOTES, { params: { path: { personId: PERSON } } });
  });

  it('says when there is no note yet', async () => {
    mocks.get.mockResolvedValue(ok([]));
    render(<NotesPanel personId={PERSON} name="Sam" />);
    expect(await screen.findByText('No notes yet.')).toBeTruthy();
  });

  it('reports a failed load and retries', async () => {
    mocks.get.mockResolvedValueOnce(failed(500)).mockResolvedValueOnce(ok([active]));
    render(<NotesPanel personId={PERSON} name="Sam" />);
    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('Wants a mentor')).toBeTruthy();
  });

  it('adds a note through the typed client and reloads', async () => {
    mocks.get.mockResolvedValueOnce(ok([])).mockResolvedValueOnce(ok([active]));
    mocks.post.mockResolvedValue(ok(active, 201));
    render(<NotesPanel personId={PERSON} name="Sam" />);
    await screen.findByText('No notes yet.');
    await userEvent.type(screen.getByLabelText('New note'), 'Wants a mentor');
    await userEvent.click(screen.getByRole('button', { name: 'Add the note' }));
    expect(await screen.findByText('Wants a mentor')).toBeTruthy();
    expect(mocks.post).toHaveBeenCalledWith(NOTES, {
      params: { path: { personId: PERSON } },
      body: { text: 'Wants a mentor' },
    });
    expect((screen.getByLabelText('New note') as HTMLTextAreaElement).value).toBe('');
  });

  it('does not send a blank note', async () => {
    mocks.get.mockResolvedValue(ok([]));
    render(<NotesPanel personId={PERSON} name="Sam" />);
    await screen.findByText('No notes yet.');
    await userEvent.type(screen.getByLabelText('New note'), '   ');
    await userEvent.click(screen.getByRole('button', { name: 'Add the note' }));
    expect(mocks.post).not.toHaveBeenCalled();
  });

  it('asks for an encryption key when the API answers 409', async () => {
    mocks.get.mockResolvedValue(ok([]));
    mocks.post.mockResolvedValue(failed(409));
    render(<NotesPanel personId={PERSON} name="Sam" />);
    await screen.findByText('No notes yet.');
    await userEvent.type(screen.getByLabelText('New note'), 'x');
    await userEvent.click(screen.getByRole('button', { name: 'Add the note' }));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'Create your encryption key first: notes are stored encrypted.',
    );
  });
});

describe('PersonPage with the notes module', () => {
  const sam = { id: PERSON, displayName: 'Sam Doe', email: 'sam.doe@example.com' };
  const answer = (path: string) => Promise.resolve(ok(path === NOTES ? [] : [sam]));

  it('offers the notes of a person when the module is enabled', async () => {
    mocks.get.mockImplementation(answer);
    render(<PersonPage personId={PERSON} notesEnabled />);
    await userEvent.click(await screen.findByRole('button', { name: 'More actions for Sam Doe' }));
    const button = screen.getByRole('button', { name: '1:1 notes on Sam Doe' });
    await userEvent.click(button);
    expect(button.getAttribute('aria-expanded')).toBe('true');
    expect(await screen.findByText('No notes yet.')).toBeTruthy();
  });

  it('hides the notes when the module is off', async () => {
    mocks.get.mockImplementation(answer);
    render(<PersonPage personId={PERSON} />);
    await userEvent.click(await screen.findByRole('button', { name: 'More actions for Sam Doe' }));
    expect(screen.queryByRole('button', { name: '1:1 notes on Sam Doe' })).toBeNull();
  });
});

describe('loadEnabledModules', () => {
  it('reads the enabled modules, and says none when the API cannot tell', async () => {
    mocks.get.mockResolvedValueOnce(ok({ enabled: ['example-notes'] }));
    await expect(loadEnabledModules()).resolves.toEqual(['example-notes']);
    expect(mocks.get).toHaveBeenCalledWith('/api/modules');
    mocks.get.mockResolvedValueOnce(ok({ enabled: [] }));
    await expect(loadEnabledModules()).resolves.toEqual([]);
    mocks.get.mockResolvedValueOnce(failed(401));
    await expect(loadEnabledModules()).resolves.toEqual([]);
    mocks.get.mockRejectedValueOnce(new Error('offline'));
    await expect(loadEnabledModules()).resolves.toEqual([]);
  });
});
