/**
 * Silent re-sign-in (Google mode): sessions last one hour, so when the API answers 401 to a
 * manager who was signed in, the browser goes back through Google with no prompt, at most once
 * per window for the whole browser, and lands where the manager was. Local mode never arms it.
 */

import { isPublicPath } from './public/public-page';

/** Set while a manager is signed in with Google; cleared at sign-out, in every tab. */
const SIGNED_IN_KEY = 'bosco.googleSignedIn';
/** When this browser last tried a silent sign-in (epoch milliseconds); shared by its tabs. */
const ATTEMPT_KEY = 'bosco.silentSignInAt';
/** The page to come back to after the round trip through Google (silent or not). */
const RETURN_KEY = 'bosco.returnHash';

/** A 401 this soon after an attempt means it did not work, or another tab is on it: wait. */
export const SILENT_RETRY_MS = 5 * 60 * 1000;
export const SILENT_LOGIN_PATH = '/api/auth/login?silent=1';

// Only a plain page of this app (#people, #teams): never a URL, so never an open redirect.
// Capped well below a public token's 43 characters, so a token never lands in storage.
const SECTION_HASH = /^#[A-Za-z][\w-]{0,31}$/;

/** Storage can throw (privacy settings, sandboxed frame): then there is no silent sign-in. */
function attempt<T>(action: () => T, fallback: T): T {
  try {
    return action();
  } catch (error) {
    console.warn('[auth] Browser storage unavailable; no silent re-sign-in or return page:', error);
    return fallback;
  }
}

export function rememberSignedIn(): void {
  attempt(() => localStorage.setItem(SIGNED_IN_KEY, '1'), undefined);
}

export function forgetSignedIn(): void {
  attempt(() => localStorage.removeItem(SIGNED_IN_KEY), undefined);
}

/** Keeps the current page for after the round trip through Google; anything else drops it. */
function saveReturnHash(): void {
  const hash = window.location.hash;
  // Removed first: a failed write must not leave the older page to be restored.
  sessionStorage.removeItem(RETURN_KEY);
  if (SECTION_HASH.test(hash)) sessionStorage.setItem(RETURN_KEY, hash);
}

/**
 * Called when the manager follows the sign-in link: the API sends them back to the app root,
 * so the page they were on is kept here, never in the redirect (no open redirect to guard).
 * shortcut: sessionStorage is per tab, so a sign-in opened in a new tab lands on Today; carry
 * the page through the server only if managers ask for it.
 */
export function rememberReturnHash(): void {
  attempt(saveReturnHash, undefined);
}

/**
 * Called on every 401. Returns true when the browser is sent to the silent login. Within the
 * window after an attempt it does nothing (the signed-out panel stays), so nothing can loop.
 */
export function startSilentSignIn(
  navigate: (url: string) => void = (url) => window.location.assign(url),
  now: number = Date.now(),
): boolean {
  return attempt(() => {
    // A public token page has no session to renew, and its hash is a token.
    if (isPublicPath(window.location.pathname)) return false;
    if (localStorage.getItem(SIGNED_IN_KEY) === null) return false;
    const last = Number(localStorage.getItem(ATTEMPT_KEY));
    // Either side of now: a clock moved back a little still waits, one moved back far does not.
    if (last > 0 && Math.abs(now - last) < SILENT_RETRY_MS) return false;
    localStorage.setItem(ATTEMPT_KEY, String(now));
    saveReturnHash();
    navigate(SILENT_LOGIN_PATH);
    return true;
  }, false);
}

/** Once signed in again, goes back to the section saved before the round trip, once. */
export function restoreReturnHash(): void {
  const hash = attempt(() => {
    const stored = sessionStorage.getItem(RETURN_KEY);
    sessionStorage.removeItem(RETURN_KEY);
    return stored;
  }, null);
  if (hash !== null && SECTION_HASH.test(hash)) window.location.hash = hash;
}
