import type { ApiPaths } from '@bosco/api-client';
import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { apiClient } from './api';
import EraseConfirm from './people/erase-confirm';
import { erasePerson } from './people/people-api';
import { ExportStatus, usePersonExport } from './people/use-person-export';
import { forgetSignedIn, rememberReturnHash, rememberSignedIn } from './silent-sign-in';

export type Account =
  ApiPaths['/api/auth/me']['get']['responses'][200]['content']['application/json'];

type Session =
  | { kind: 'checking' }
  | { kind: 'unknown' }
  | { kind: 'signedOut' }
  | { kind: 'signedIn'; account: Account };

type Problem = 'denied' | 'failed' | 'checkFailed' | 'signOutFailed' | 'signOutEverywhereFailed';

const AUTH_ERROR_PARAM = 'auth_error';

/** The refusal code the API put in the URL after a sign-in attempt; anything else is ignored. */
function readAuthError(): Problem | null {
  const code = new URLSearchParams(window.location.search).get(AUTH_ERROR_PARAM);
  return code === 'denied' || code === 'failed' ? code : null;
}

/** Removes auth_error from the address bar, so a reload or a shared link does not replay it. */
function clearAuthError(): void {
  const url = new URL(window.location.href);
  if (!url.searchParams.has(AUTH_ERROR_PARAM)) return;
  url.searchParams.delete(AUTH_ERROR_PARAM);
  window.history.replaceState(window.history.state, '', url);
}

/** Asks the API who is signed in: 401 means nobody, any other failure is a problem. */
async function loadSession(): Promise<Session | null> {
  try {
    const { data, response } = await apiClient.GET('/api/auth/me');
    if (data !== undefined) {
      if (data.mode === 'google') rememberSignedIn();
      return { kind: 'signedIn', account: data };
    }
    return response.status === 401 ? { kind: 'signedOut' } : null;
  } catch {
    return null;
  }
}

/** Ends this browser's session, or every session of the manager (every device). */
async function signOut(everywhere: boolean): Promise<boolean> {
  try {
    const path = everywhere ? '/api/auth/logout-everywhere' : '/api/auth/logout';
    const { response } = await apiClient.POST(path);
    return response.ok;
  } catch {
    return false;
  }
}

interface AuthPanelProps {
  /** Told whenever the session changes: the manager signed in, or null. The page shows manager
   * screens only when signed in. */
  onAccountChange?: (account: Account | null) => void;
}

/** Sign-in and sign-out of the manager, from the session cookie the API sets. */
export default function AuthPanel({ onAccountChange }: AuthPanelProps) {
  const { t } = useTranslation();
  const [session, setSession] = useState<Session>({ kind: 'checking' });
  const [problem, setProblem] = useState<Problem | null>(readAuthError);
  const [justSignedOut, setJustSignedOut] = useState<'here' | 'everywhere' | 'erased' | null>(null);
  const [confirmingErase, setConfirmingErase] = useState(false);
  const [exported, runExport] = usePersonExport();
  const signInLink = useRef<HTMLAnchorElement>(null);
  const eraseButton = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    clearAuthError();
    let active = true;
    void loadSession().then((loaded) => {
      if (!active) return;
      // A failed check says nothing about the mode: no sign-in link (it is a 404 in local mode).
      setSession(loaded ?? { kind: 'unknown' });
      // A refused sign-in says more than a failed check: keep it on screen.
      if (loaded === null) setProblem((shown) => shown ?? 'checkFailed');
    });
    return () => {
      active = false;
    };
  }, []);

  const account = session.kind === 'signedIn' ? session.account : null;
  useEffect(() => {
    onAccountChange?.(account);
  }, [onAccountChange, account]);

  // The sign-out button is gone once signed out: keep keyboard focus in the panel.
  useEffect(() => {
    if (justSignedOut) signInLink.current?.focus();
  }, [justSignedOut]);

  const handleSignOut = async (everywhere: boolean) => {
    // First, so the 401 of a session already gone cannot send the manager back through Google.
    // A failed sign-out re-arms it: loadSession() below finds the session still there.
    forgetSignedIn();
    // A failed call can still mean the session is gone (a lost response, a concurrent sign-out
    // that made this request a 401): ask the API before showing a failure.
    if ((await signOut(everywhere)) || (await loadSession())?.kind === 'signedOut') {
      setProblem(null);
      setSession({ kind: 'signedOut' });
      setJustSignedOut(everywhere ? 'everywhere' : 'here');
    } else {
      setProblem(everywhere ? 'signOutEverywhereFailed' : 'signOutFailed');
    }
  };

  const cancelErase = () => {
    setConfirmingErase(false);
    eraseButton.current?.focus();
  };

  // Erasing myself ends every session of mine: back to the signed-out app.
  const eraseMyself = async (personId: string) => {
    // First, as for sign-out: a silent re-sign-in would create a new account behind my back.
    forgetSignedIn();
    const failure = await erasePerson(personId);
    if (failure !== null) {
      // Only a definite refusal leaves the session alive: after a 404, a 401 or a lost answer
      // the account may be gone, and a silent sign-in would recreate it.
      if (!['notFound', 'signedOut', 'failed'].includes(failure.problem)) rememberSignedIn();
      return failure;
    }
    setConfirmingErase(false);
    setProblem(null);
    setSession({ kind: 'signedOut' });
    setJustSignedOut('erased');
    return null;
  };

  const me = session.kind === 'signedIn' ? session.account : null;
  const myPersonId = me?.personId ?? null;

  let status = '';
  if (session.kind === 'checking') status = t('home.auth.checking');
  else if (session.kind === 'signedOut' && justSignedOut === 'here') {
    status = t('home.auth.signedOut');
  } else if (session.kind === 'signedOut' && justSignedOut === 'everywhere') {
    status = t('home.auth.signedOutEverywhere');
  } else if (session.kind === 'signedOut' && justSignedOut === 'erased') {
    status = t('home.auth.erased');
  }

  return (
    <section>
      <h2>{t('home.auth.title')}</h2>
      <p role="status">{status}</p>
      {problem !== null && <p role="alert">{t(`home.auth.problem.${problem}`)}</p>}
      {session.kind === 'signedOut' && (
        // A full-page navigation: the API redirects to Google, then back to the app.
        <a ref={signInLink} href="/api/auth/login" onClick={rememberReturnHash}>
          {t('home.auth.signIn')}
        </a>
      )}
      {session.kind === 'signedIn' && session.account.mode === 'local' && (
        // Local mode has no sign-in or sign-out: the API acts as this one manager.
        <p>{t('home.auth.localAs', { name: session.account.displayName })}</p>
      )}
      {session.kind === 'signedIn' && session.account.mode === 'google' && (
        <>
          <p>
            {t('home.auth.signedInAs', {
              name: session.account.displayName,
              email: session.account.email,
            })}
          </p>
          <button type="button" onClick={() => void handleSignOut(false)}>
            {t('home.auth.signOut')}
          </button>
          <button type="button" onClick={() => void handleSignOut(true)}>
            {t('home.auth.signOutEverywhere')}
          </button>
        </>
      )}
      {me !== null && myPersonId !== null && (
        <>
          {' '}
          <button
            type="button"
            disabled={exported === 'pending'}
            onClick={() => void runExport(myPersonId, me.displayName)}
          >
            {t('home.auth.exportMine')}
          </button>
          {/* Local mode keeps one cached account for the whole process: never erase it. */}
          {me.mode === 'google' && (
            <>
              {' '}
              <button
                ref={eraseButton}
                type="button"
                aria-expanded={confirmingErase}
                onClick={() => setConfirmingErase(!confirmingErase)}
              >
                {t('home.auth.eraseMine')}
              </button>
            </>
          )}
          <ExportStatus state={exported} name={me.displayName} />
          {confirmingErase && (
            <EraseConfirm
              title={t('home.auth.eraseTitle')}
              warning={t('home.auth.eraseWarning')}
              confirmLabel={t('home.auth.eraseConfirm')}
              action="eraseSelf"
              onConfirm={() => eraseMyself(myPersonId)}
              onCancel={cancelErase}
            />
          )}
        </>
      )}
    </section>
  );
}
