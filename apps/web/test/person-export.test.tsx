import type { ApiPaths } from '@bosco/api-client';

import { i18n } from '../src/i18n';
import { exportFileName } from '../src/people/export-file';
import PeoplePanel from '../src/people/people-panel';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Person =
  ApiPaths['/api/people']['get']['responses'][200]['content']['application/json'][number];
interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}

const sam: Person = {
  id: '00000000-0000-4000-8000-000000000011',
  displayName: 'Sam Doé',
  email: 'sam.doe@example.com',
};
const file = new Blob(['{"person":{}}'], { type: 'application/json' });

const mocks = vi.hoisted(() => ({
  people: vi.fn((): Promise<Result> => Promise.resolve({ response: { status: 200, ok: true } })),
  exportCall: vi.fn<(path: string, options: unknown) => Promise<Result>>(() =>
    Promise.resolve({ response: { status: 200, ok: true } }),
  ),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    GET: (path: string, options?: unknown) =>
      path === '/api/people' ? mocks.people() : mocks.exportCall(path, options),
    use: vi.fn(),
  }),
}));

function ok(data: unknown): Result {
  return { data, response: { status: 200, ok: true } };
}
function failed(status: number): Result {
  return { error: {}, response: { status, ok: false } };
}

const saved: { name: string; href: string }[] = [];

// Export and erase sit behind the row's "More actions" disclosure: open it.
async function renderSam(more = 'More actions for Sam Doé') {
  mocks.people.mockResolvedValue(ok([sam]));
  render(<PeoplePanel />);
  await waitFor(() => expect(screen.queryByText('Loading your people…')).toBeNull());
  fireEvent.click(await screen.findByRole('button', { name: more }));
}

describe('PersonRow export', () => {
  beforeEach(async () => {
    mocks.people.mockReset();
    mocks.exportCall.mockReset();
    saved.length = 0;
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date(2026, 11, 1, 9, 30));
    URL.createObjectURL = vi.fn(() => 'blob:export');
    URL.revokeObjectURL = vi.fn();
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      saved.push({ name: this.download, href: this.href });
    });
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('downloads the export as a file named after the person and the date', async () => {
    const user = userEvent.setup();
    mocks.exportCall.mockResolvedValue(ok(file));
    await renderSam();

    await user.click(screen.getByRole('button', { name: 'Export the data of Sam Doé' }));

    expect(mocks.exportCall).toHaveBeenCalledWith('/api/people/{id}/export', {
      params: { path: { id: sam.id } },
      parseAs: 'blob',
    });
    expect(await screen.findByText('Data of Sam Doé downloaded.')).toBeDefined();
    expect(URL.createObjectURL).toHaveBeenCalledWith(file);
    expect(saved).toEqual([{ name: 'bosco-export-sam-doe-2026-12-01.json', href: 'blob:export' }]);
  });

  it('shows the export in progress and blocks a second click', async () => {
    const user = userEvent.setup();
    let answer: (result: Result) => void = () => undefined;
    mocks.exportCall.mockReturnValue(new Promise<Result>((resolve) => (answer = resolve)));
    await renderSam();

    const button = screen.getByRole('button', { name: 'Export the data of Sam Doé' });
    await user.click(button);

    expect(screen.getByText('Preparing the export…')).toBeDefined();
    expect((button as HTMLButtonElement).disabled).toBe(true);
    answer(ok(file));
    expect(await screen.findByText('Data of Sam Doé downloaded.')).toBeDefined();
    expect((button as HTMLButtonElement).disabled).toBe(false);
  });

  it('says the person is no longer mine on a 404, saves nothing and reloads the list', async () => {
    const user = userEvent.setup();
    mocks.exportCall.mockResolvedValue(failed(404));
    await renderSam();

    await user.click(screen.getByRole('button', { name: 'Export the data of Sam Doé' }));

    const item = screen.getByRole('listitem');
    expect((await within(item).findByRole('alert')).textContent).toBe(
      'This person is not among the people you manage any more.',
    );
    expect(saved).toEqual([]);
    await waitFor(() => expect(mocks.people).toHaveBeenCalledTimes(2));
  });

  it('shows the shared message when the API cannot be reached', async () => {
    const user = userEvent.setup();
    mocks.exportCall.mockRejectedValue(new TypeError('network'));
    await renderSam();

    await user.click(screen.getByRole('button', { name: 'Export the data of Sam Doé' }));

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
    expect(saved).toEqual([]);
  });

  it('shows the shared message and frees the button when the browser cannot save', async () => {
    const user = userEvent.setup();
    mocks.exportCall.mockResolvedValue(ok(file));
    URL.createObjectURL = vi.fn(() => {
      throw new Error('blocked');
    });
    await renderSam();

    const button = screen.getByRole('button', { name: 'Export the data of Sam Doé' });
    await user.click(button);

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
    expect((button as HTMLButtonElement).disabled).toBe(false);
  });

  it('names the file "person" when the name has no ASCII letter or digit', () => {
    expect(exportFileName('李 雷', new Date(2027, 0, 9))).toBe(
      'bosco-export-person-2027-01-09.json',
    );
  });

  it('is labelled in French', async () => {
    await i18n.changeLanguage('fr');
    await renderSam('Plus d’actions pour Sam Doé');

    expect(screen.getByRole('button', { name: 'Exporter les données de Sam Doé' })).toBeDefined();
  });
});
