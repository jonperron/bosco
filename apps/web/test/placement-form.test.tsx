import PlacementForm from '../src/career/placement-form';
import type { CareerPath, PathSummary } from '../src/career/training-api';
import { i18n } from '../src/i18n';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const PATH_ID = '00000000-0000-4000-8000-000000000601';
const LEVEL_1 = '00000000-0000-4000-8000-000000000611';
const LEVEL_2 = '00000000-0000-4000-8000-000000000612';

const edited = { editedAt: '2026-11-01T10:00:00.000Z', editedBy: null };
const PATH = {
  id: PATH_ID,
  name: 'Engineering',
  levels: [
    { id: LEVEL_1, name: 'Engineer', ...edited },
    { id: LEVEL_2, name: 'Senior engineer', ...edited },
  ],
} as unknown as CareerPath;
const SUMMARY = { id: PATH_ID, name: 'Engineering' } as unknown as PathSummary;

const mocks = vi.hoisted(() => ({ loadPath: vi.fn() }));

vi.mock('../src/career/training-api', () => ({ loadPath: mocks.loadPath }));

beforeEach(async () => {
  await i18n.changeLanguage('en');
  // The first load answers; any reload stays pending, as a slow server would.
  mocks.loadPath
    .mockResolvedValueOnce({ kind: 'loaded', value: PATH })
    .mockReturnValue(new Promise(() => {}));
});

afterEach(() => {
  cleanup();
  mocks.loadPath.mockReset();
});

describe('PlacementForm', () => {
  it('keeps the loaded levels and the picks when the current path is picked again', async () => {
    render(<PlacementForm paths={[SUMMARY]} placement={null} path={null} onSubmit={vi.fn()} />);
    const current = screen.getByLabelText<HTMLSelectElement>('Level now');
    const target = screen.getByLabelText<HTMLSelectElement>('Goal level');
    await screen.findAllByRole('option', { name: 'Engineer' });
    fireEvent.change(current, { target: { value: LEVEL_1 } });
    fireEvent.change(target, { target: { value: LEVEL_2 } });

    fireEvent.change(screen.getByLabelText('Path'), { target: { value: PATH_ID } });

    expect(current.disabled).toBe(false);
    expect(target.disabled).toBe(false);
    expect(current.value).toBe(LEVEL_1);
    expect(target.value).toBe(LEVEL_2);
    expect(screen.getAllByRole('option', { name: 'Senior engineer' })).toHaveLength(2);
    expect(mocks.loadPath).toHaveBeenCalledTimes(1);
  });
});
