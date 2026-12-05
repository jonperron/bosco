import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { i18n } from '../src/i18n';
import { isPublicPath, publicTokenFromPath } from '../src/public/public-page';
import Root from '../src/root';

const mocks = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({ use: vi.fn(), GET: mocks.get, POST: mocks.post }),
}));

const TOKEN = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';

describe('public token links', () => {
  beforeEach(async () => {
    mocks.get.mockReset();
    mocks.post.mockReset();
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  it('reads the token of a /s/ path, case kept, and nothing else', () => {
    expect(publicTokenFromPath(`/s/${TOKEN}`)).toBe(TOKEN);
    expect(publicTokenFromPath(`/s/${TOKEN}/`)).toBe(TOKEN);
    expect(publicTokenFromPath('/s/short')).toBeNull();
    expect(publicTokenFromPath(`/s/${TOKEN}A`)).toBeNull();
    expect(publicTokenFromPath(`/s/${TOKEN.slice(1)}+`)).toBeNull();
    expect(publicTokenFromPath(`/x/${TOKEN}`)).toBeNull();
    expect(isPublicPath(`/s/${TOKEN}`)).toBe(true);
    expect(isPublicPath('/')).toBe(false);
    expect(isPublicPath('/people')).toBe(false);
  });

  it('renders /s/<token> outside the app shell, with no session call', () => {
    render(<Root pathname={`/s/${TOKEN}`} />);
    expect(screen.getByRole('heading', { level: 1, name: 'This link does not work' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Sign in with Google' })).toBeNull();
    expect(document.querySelector('.app-shell')).toBeNull();
    expect(mocks.get).not.toHaveBeenCalled();
  });

  it('switches the public page to French', async () => {
    render(<Root pathname={`/s/${TOKEN}`} />);
    await userEvent.click(screen.getByRole('button', { name: 'Français' }));
    expect(
      screen.getByRole('heading', { level: 1, name: 'Ce lien ne fonctionne pas' }),
    ).toBeTruthy();
  });

  it('shows the public page, not the app, for a broken link', () => {
    render(<Root pathname="/s/short" />);
    expect(screen.getByRole('heading', { level: 1, name: 'This link does not work' })).toBeTruthy();
    expect(mocks.get).not.toHaveBeenCalled();
  });
});
