/**
 * Silent re-sign-in (Google mode): sessions last one hour, so when the API answers 401 to a
 * manager who was signed in, the browser goes back through Google with no prompt, at most once
 * per window, and lands where the manager was. Local mode never arms it.
 */

/** Set while a manager is signed in with Google; cleared at sign-out, in every tab. */
const SIGNED_IN_KEY = 'bosco.googleSignedIn';
/** When this tab last tried a silent sign-in (epoch milliseconds). */
const ATTEMPT_KEY = 'bosco.silentSignInAt';
/** The section to come back to after the round trip through Google. */
const RETURN_KEY = 'bosco.returnHash';

/** A second 401 this soon after an attempt means it did not work: stay signed out. */
export const SILENT_RETRY_MS = 5 * 60 * 1000;
export const SILENT_LOGIN_PATH = '/api/auth/login?silent=1';

// Only a plain section of this page (#people, #teams): never a URL, so never an open redirect.
const SECTION_HASH = /^#[A-Za-z][\w-]*$/;

/** Storage can throw (privacy settings, sandboxed frame): then there is no silent sign-in. */
function attempt<T>(action: () => T, fallback: T): T {
  try {
    return action();
  } catch (error) {
    console.warn('[auth] Browser storage unavailable; no silent re-sign-in:', error);
    return fallback;
  }
}

export function rememberSignedIn(): void {
  attempt(() => localStorage.setItem(SIGNED_IN_KEY, '1'), undefined);
}

export function forgetSignedIn(): void {
  attempt(() => localStorage.removeItem(SIGNED_IN_KEY), undefined);
}

/**
 * Called on every 401. Returns true when the browser is sent to the silent login. A second 401
 * within the window gives up for good (until the next sign-in), so nothing can loop.
 */
export function startSilentSignIn(
  navigate: (url: string) => void = (url) => window.location.assign(url),
  now: number = Date.now(),
): boolean {
  return attempt(() => {
    if (localStorage.getItem(SIGNED_IN_KEY) === null) return false;
    const last = Number(sessionStorage.getItem(ATTEMPT_KEY));
    // A date in the future (the clock moved back) counts as recent too.
    if (last > 0 && now - last < SILENT_RETRY_MS) {
      localStorage.removeItem(SIGNED_IN_KEY);
      return false;
    }
    sessionStorage.setItem(ATTEMPT_KEY, String(now));
    const hash = window.location.hash;
    if (SECTION_HASH.test(hash)) sessionStorage.setItem(RETURN_KEY, hash);
    else sessionStorage.removeItem(RETURN_KEY);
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
