import ProfileSection from '../src/career/profile-section';
import { i18n } from '../src/i18n';
import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}

const SAM = '00000000-0000-4000-8000-000000000011';
const PATH_ID = '00000000-0000-4000-8000-000000000601';
const LEVEL_1 = '00000000-0000-4000-8000-000000000611';
const LEVEL_2 = '00000000-0000-4000-8000-000000000612';
const LEVEL_3 = '00000000-0000-4000-8000-000000000613';

const PROFILE = '/api/modules/career/people/{personId}/profile';
const PLACEMENT = '/api/modules/career/people/{personId}/placement';
const PATH = '/api/modules/career/career-paths/{pathId}';

const edited = { editedAt: '2026-11-01T10:00:00.000Z', editedBy: null };

function ok(data: unknown): Result {
  return { data, response: { status: 200, ok: true } };
}
function failed(status: number, code?: string): Result {
  return { error: code === undefined ? {} : { code }, response: { status, ok: false } };
}

const mocks = vi.hoisted(() => ({ get: vi.fn() }));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({ use: vi.fn(), GET: mocks.get }),
}));

let answers: Record<string, Result> = {};

function serve(extra: Record<string, Result> = {}) {
  answers = {
    [PROFILE]: ok({
      counts: { oneOnOnes: 3, objectives: 5, trainingItems: 2 },
      history: [
        { kind: 'objective_done', on: '2026-11-20', title: 'Mentor a joiner', year: 2026 },
        { kind: 'objective_done', on: '2025-12-01', title: 'Ship the importer', year: 2025 },
      ],
    }),
    [PLACEMENT]: ok({
      pathId: PATH_ID,
      currentLevelId: LEVEL_1,
      targetLevelId: LEVEL_2,
      targetDate: '2027-06-30',
    }),
    [PATH]: ok({
      id: PATH_ID,
      name: 'Engineering',
      levels: [
        { id: LEVEL_1, name: 'Engineer', ...edited },
        { id: LEVEL_2, name: 'Senior engineer', ...edited },
        { id: LEVEL_3, name: 'Staff engineer', ...edited },
      ],
      competencies: [],
      cells: [],
      ...edited,
    }),
    ...extra,
  };
}

async function renderSection(onOpenTraining = vi.fn(), onOpenObjectives = vi.fn()) {
  const user = userEvent.setup();
  render(
    <ProfileSection
      personId={SAM}
      name="Sam Doe"
      onOpenTraining={onOpenTraining}
      onOpenObjectives={onOpenObjectives}
    />,
  );
  await waitFor(() => expect(screen.queryByText('Loading the career profile…')).toBeNull());
  return user;
}

const part = (name: string) => screen.getByRole('region', { name });

describe('ProfileSection', () => {
  beforeEach(async () => {
    await i18n.changeLanguage('en');
    mocks.get.mockReset();
    serve();
    mocks.get.mockImplementation((path: string) => Promise.resolve(answers[path] ?? failed(404)));
  });

  afterEach(cleanup);

  it('shows the levels of the path with the current and goal ones marked', async () => {
    await renderSection();
    const path = part('Career path');
    expect(path.textContent).toContain('Engineering');
    const levels = within(path)
      .getAllByRole('listitem')
      .map((level) => level.textContent);
    expect(levels).toEqual([
      'Engineer · current level',
      'Senior engineer · goal',
      'Staff engineer',
    ]);
    expect(path.textContent).toContain('Goal by Jun 30, 2027');
    // Each read names this person, and the path of their placement.
    for (const route of [PROFILE, PLACEMENT]) {
      expect(mocks.get).toHaveBeenCalledWith(route, { params: { path: { personId: SAM } } });
    }
    expect(mocks.get).toHaveBeenCalledWith(PATH, { params: { path: { pathId: PATH_ID } } });
  });

  it('offers the training plan, where the path is edited, and has no form of its own', async () => {
    const onOpenTraining = vi.fn();
    const user = await renderSection(onOpenTraining);
    expect(screen.queryByRole('combobox')).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Edit in the training plan' }));
    expect(onOpenTraining).toHaveBeenCalledOnce();
  });

  it('links the history and the objectives count to the objectives tab', async () => {
    const onOpenObjectives = vi.fn();
    const user = await renderSection(vi.fn(), onOpenObjectives);
    await user.click(screen.getByRole('button', { name: 'See the objectives' }));
    expect(onOpenObjectives).toHaveBeenCalledOnce();
  });

  it('says so when the person is on no path', async () => {
    serve({ [PLACEMENT]: failed(404, 'placement_not_found') });
    await renderSection();
    expect(part('Career path').textContent).toContain('Sam Doe is on no career path yet.');
    expect(mocks.get).not.toHaveBeenCalledWith(PATH, expect.anything());
  });

  it('lists the history lines, newest first', async () => {
    await renderSection();
    const lines = within(part('History'))
      .getAllByRole('listitem')
      .map((line) => line.textContent);
    expect(lines).toEqual([
      'Nov 20, 2026 · objective done: Mentor a joiner (2026)',
      'Dec 1, 2025 · objective done: Ship the importer (2025)',
    ]);
  });

  it('shows an empty history plainly', async () => {
    serve({
      [PROFILE]: ok({ counts: { oneOnOnes: 0, objectives: 0, trainingItems: 0 }, history: [] }),
      [PLACEMENT]: failed(404, 'placement_not_found'),
    });
    await renderSection();
    expect(part('History').textContent).toContain('Nothing recorded yet.');
  });

  it('counts the data kept on the record', async () => {
    await renderSection();
    const data = part('Data on this record');
    const terms = within(data)
      .getAllByRole('term')
      .map((term) => term.textContent);
    const values = within(data)
      .getAllByRole('definition')
      .map((value) => value.textContent);
    expect(terms).toEqual(['1:1s (encrypted notes)', 'Objectives', 'Training items']);
    expect(values).toEqual(['3', '5', '2']);
  });

  it('shows an error and loads again on retry', async () => {
    serve({ [PROFILE]: failed(500) });
    const user = await renderSection();
    expect(screen.getByRole('alert')).toBeTruthy();
    serve();
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(part('Data on this record')).toBeTruthy());
  });

  it('speaks French', async () => {
    await i18n.changeLanguage('fr');
    await renderSection();
    expect(part('Parcours de carrière').textContent).toContain('Senior engineer · niveau visé');
    expect(part('Données de cette fiche')).toBeTruthy();
  });
});
