import { i18n } from '../src/i18n';
import ManagerKeyPanel from '../src/crypto/manager-key-panel';
import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}

const RECOVERY_KEY = 'q83vEjRWeJq83vEjRWeJq83vEjRWeJq83vEjRWeJAAA=';

function ok(data: unknown, status = 200): Result {
  return { data, response: { status, ok: true } };
}
function failed(status: number): Result {
  return { error: {}, response: { status, ok: false } };
}

const mocks = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({ use: vi.fn(), GET: mocks.get, POST: mocks.post }),
}));

const status = (hasKey: boolean, encryptionAvailable = true) =>
  mocks.get.mockResolvedValue(ok({ hasKey, encryptionAvailable }));

describe('ManagerKeyPanel', () => {
  beforeEach(async () => {
    mocks.get.mockReset();
    mocks.post.mockReset();
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  it('shows the recovery key once after creating the key, then forgets it', async () => {
    const user = userEvent.setup();
    status(false);
    mocks.post.mockResolvedValue(ok({ recoveryKey: RECOVERY_KEY }, 201));
    render(<ManagerKeyPanel />);

    expect(screen.getByText('Loading your encryption key…')).toBeDefined();
    await user.click(await screen.findByRole('button', { name: 'Create my encryption key' }));

    expect(mocks.post).toHaveBeenCalledWith('/api/manager-key');
    expect(screen.getByText(RECOVERY_KEY)).toBeDefined();
    expect(screen.getByText(/Save it now/)).toBeDefined();
    await user.click(screen.getByRole('button', { name: 'I have saved it' }));

    expect(screen.queryByText(RECOVERY_KEY)).toBeNull();
    expect(screen.getByText('Your encryption key is set up.')).toBeDefined();
  });

  it('offers no creation once a key exists', async () => {
    status(true);
    render(<ManagerKeyPanel />);

    expect(await screen.findByText('Your encryption key is set up.')).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Create my encryption key' })).toBeNull();
  });

  it('says encryption is not configured on this install', async () => {
    status(false, false);
    render(<ManagerKeyPanel />);

    expect(await screen.findByText(/not configured on this install/)).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Create my encryption key' })).toBeNull();
  });

  it('a creation answered 409 says the key exists and shows no recovery key', async () => {
    const user = userEvent.setup();
    status(false);
    mocks.post.mockResolvedValue(failed(409));
    render(<ManagerKeyPanel />);
    const create = await screen.findByRole('button', { name: 'Create my encryption key' });

    status(true);
    await user.click(create);

    expect((await screen.findByRole('alert')).textContent).toMatch(
      /already have an encryption key/,
    );
    expect(await screen.findByText('Your encryption key is set up.')).toBeDefined();
  });

  it('a failed status load says so, and a retry loads it', async () => {
    const user = userEvent.setup();
    mocks.get.mockResolvedValue(failed(500));
    render(<ManagerKeyPanel />);

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
    status(true);
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('Your encryption key is set up.')).toBeDefined();
  });

  it('is translated into French', async () => {
    await i18n.changeLanguage('fr');
    status(false);
    render(<ManagerKeyPanel />);

    expect(await screen.findByRole('heading', { name: 'Clé de chiffrement' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Créer ma clé de chiffrement' })).toBeDefined();
  });
});
