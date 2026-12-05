import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  forgetSignedIn,
  rememberSignedIn,
  restoreReturnHash,
  SILENT_RETRY_MS,
  startSilentSignIn,
} from '../src/silent-sign-in';

const NOW = 1_800_000_000_000;
// The shape of a public survey token: 43 base64url characters.
const TOKEN = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';

describe('startSilentSignIn', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    window.history.replaceState(null, '', '/');
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('does nothing for a browser that was not signed in with Google', () => {
    const navigate = vi.fn();

    expect(startSilentSignIn(navigate, NOW)).toBe(false);
    expect(navigate).not.toHaveBeenCalled();
  });

  it('sends a signed-in manager through the silent login once', () => {
    rememberSignedIn();
    const navigate = vi.fn();

    expect(startSilentSignIn(navigate, NOW)).toBe(true);
    expect(navigate).toHaveBeenCalledExactlyOnceWith('/api/auth/login?silent=1');
  });

  it('tries at most once per retry window, and keeps the manager signed out in between', () => {
    rememberSignedIn();
    const navigate = vi.fn();
    startSilentSignIn(navigate, NOW);

    expect(startSilentSignIn(navigate, NOW + SILENT_RETRY_MS - 1)).toBe(false);
    expect(navigate).toHaveBeenCalledTimes(1);
    expect(startSilentSignIn(navigate, NOW + SILENT_RETRY_MS)).toBe(true);
    expect(navigate).toHaveBeenCalledTimes(2);
  });

  it('shares the retry window between tabs, so they do not race through Google', () => {
    rememberSignedIn();
    startSilentSignIn(vi.fn(), NOW);
    // Another tab: its own sessionStorage, the same localStorage.
    sessionStorage.clear();
    const navigate = vi.fn();

    expect(startSilentSignIn(navigate, NOW + 1000)).toBe(false);
    expect(navigate).not.toHaveBeenCalled();
  });

  it('treats an attempt dated in the future (clock moved back) as recent', () => {
    rememberSignedIn();
    localStorage.setItem('bosco.silentSignInAt', String(NOW + 60_000));
    const navigate = vi.fn();

    expect(startSilentSignIn(navigate, NOW)).toBe(false);
    expect(navigate).not.toHaveBeenCalled();
  });

  it('ignores an attempt dated far in the future (clock moved back by hours)', () => {
    rememberSignedIn();
    localStorage.setItem('bosco.silentSignInAt', String(NOW + 3 * SILENT_RETRY_MS));
    const navigate = vi.fn();

    expect(startSilentSignIn(navigate, NOW)).toBe(true);
  });

  it('never re-signs in after an explicit sign-out', () => {
    rememberSignedIn();
    forgetSignedIn();
    const navigate = vi.fn();

    expect(startSilentSignIn(navigate, NOW)).toBe(false);
    expect(navigate).not.toHaveBeenCalled();
  });

  it('never goes through Google from a public token page, nor keeps its token', () => {
    rememberSignedIn();
    window.history.replaceState(null, '', `/s#${TOKEN}`);
    const navigate = vi.fn();

    expect(startSilentSignIn(navigate, NOW)).toBe(false);
    expect(navigate).not.toHaveBeenCalled();
    expect(sessionStorage.getItem('bosco.returnHash')).toBeNull();
  });

  it('never saves a token-shaped hash as the section to come back to', () => {
    rememberSignedIn();
    window.history.replaceState(null, '', `/#${TOKEN}`);

    expect(startSilentSignIn(vi.fn(), NOW)).toBe(true);
    expect(sessionStorage.getItem('bosco.returnHash')).toBeNull();
  });

  it('does nothing when the browser storage is unavailable', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new DOMException('denied', 'SecurityError');
    });
    const navigate = vi.fn();

    expect(startSilentSignIn(navigate, NOW)).toBe(false);
    expect(navigate).not.toHaveBeenCalled();
  });
});

describe('restoreReturnHash', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    window.history.replaceState(null, '', '/');
  });

  it('comes back to the section the manager was on, once', () => {
    rememberSignedIn();
    window.history.replaceState(null, '', '/#teams');
    startSilentSignIn(vi.fn(), NOW);
    window.history.replaceState(null, '', '/');

    restoreReturnHash();
    expect(window.location.hash).toBe('#teams');

    window.history.replaceState(null, '', '/');
    restoreReturnHash();
    expect(window.location.hash).toBe('');
  });

  it.each(['#//evil.example', '#people?x=1', 'https://evil.example/#people', '#'])(
    'ignores a stored target that is not a plain section of this page: %s',
    (stored) => {
      sessionStorage.setItem('bosco.returnHash', stored);

      restoreReturnHash();

      expect(window.location.href).toBe(`${window.location.origin}/`);
    },
  );
});
