import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { apiClient } from './api';
import AuthPanel from './auth-panel';
import type { Account } from './auth-panel';
import PlanBuilderPanel from './career/plan-builder-panel';
import ManagerKeyPanel from './crypto/manager-key-panel';
import { changeLanguage } from './i18n';
import { loadEnabledModules } from './modules-api';
import type { SupportedLanguage } from './i18n';
import PeoplePanel from './people/people-panel';
import Sidebar from './sidebar';
import { restoreReturnHash } from './silent-sign-in';
import TeamsPanel from './teams/teams-panel';
import TodayCards from './career/today-cards';

export interface HealthState {
  kind: 'loading' | 'ok' | 'error';
  version?: string;
  uptimeSeconds?: number;
}

/**
 * Loads the health payload through the typed client. Any failure — typed
 * error or transport rejection — maps to the error state: nothing at this
 * level is recoverable, the UI then shows the recovery hint.
 */
export async function loadHealth(): Promise<HealthState> {
  try {
    const { data, error } = await apiClient.GET('/api/health');
    if (data === undefined || error !== undefined) {
      return { kind: 'error' };
    }
    return { kind: 'ok', version: data.version, uptimeSeconds: data.uptimeSeconds };
  } catch {
    return { kind: 'error' };
  }
}

/** Which greeting fits the hour: morning before noon, evening from 18:00. */
export function partOfDay(now: Date): 'morning' | 'afternoon' | 'evening' {
  const hour = now.getHours();
  if (hour < 12) return 'morning';
  return hour < 18 ? 'afternoon' : 'evening';
}

function firstNameOf(displayName: string): string {
  return displayName.trim().split(/\s+/)[0] ?? displayName;
}

export default function HomePage() {
  const { t, i18n } = useTranslation();
  const [health, setHealth] = useState<HealthState>({ kind: 'loading' });
  const [account, setAccount] = useState<Account | null>(null);
  const signedIn = account !== null;
  const [modules, setModules] = useState<string[]>([]);

  // Loads once per mount; a superseded answer (React StrictMode fires the
  // effect twice in dev) never wins the race.
  useEffect(() => {
    let active = true;
    setHealth({ kind: 'loading' });
    void loadHealth().then((state) => {
      if (active) {
        setHealth(state);
      }
    });
    return () => {
      active = false;
    };
  }, []);

  // Which module screens to show: the route needs a session, so ask once signed in.
  useEffect(() => {
    if (!signedIn) return;
    let active = true;
    void loadEnabledModules().then((enabled) => {
      if (active) setModules(enabled);
    });
    return () => {
      active = false;
    };
  }, [signedIn]);

  // After a silent re-sign-in, back to the section the manager was on, once its panel is shown.
  useEffect(() => {
    if (signedIn) restoreReturnHash();
  }, [signedIn]);

  const now = new Date();
  const dateLine = new Intl.DateTimeFormat(i18n.language, {
    weekday: 'long',
    day: 'numeric',
    month: 'long',
  }).format(now);
  const greeting = t(`today.greeting.${partOfDay(now)}`);

  const switchLanguage = (language: SupportedLanguage) => {
    void changeLanguage(language);
  };

  // "Bosco" is the brand; Français/English are language autonyms — both
  // stay invariant across locales by convention, not by omission.
  return (
    <div className="app-shell">
      <Sidebar account={account} careerEnabled={signedIn && modules.includes('career')} />
      <main id="home" className="app-main">
        <header>
          <p className="today-date">{dateLine}</p>
          <h1>
            {/* Local mode's account is a placeholder ("Local manager"), not a person to greet. */}
            {account === null || account.mode === 'local'
              ? greeting
              : t('today.greetingWithName', { greeting, name: firstNameOf(account.displayName) })}
          </h1>
        </header>

        {signedIn && modules.includes('career') && <TodayCards />}

        {/* The core screens and settings, under the today cards. AuthPanel keeps its slot
            whatever the session: moving it would remount it and lose its state. */}
        <div className="app-cards">
          {signedIn && (
            <>
              <PeoplePanel
                notesEnabled={modules.includes('example-notes')}
                careerEnabled={modules.includes('career')}
              />
              {modules.includes('career') && <PlanBuilderPanel />}
              <TeamsPanel careerEnabled={modules.includes('career')} />
            </>
          )}
          <AuthPanel onAccountChange={setAccount} />
          {signedIn && <ManagerKeyPanel />}

          <section>
            <h2>{t('home.language')}</h2>
            <div>
              <button
                type="button"
                aria-pressed={i18n.language === 'fr'}
                onClick={() => switchLanguage('fr')}
              >
                Français
              </button>
              <button
                type="button"
                aria-pressed={i18n.language === 'en'}
                onClick={() => switchLanguage('en')}
              >
                English
              </button>
            </div>
          </section>

          <section>
            <h2>{t('home.health.title')}</h2>
            <p>
              {health.kind === 'loading' && t('home.health.loading')}
              {health.kind === 'ok' &&
                t('home.health.ok', {
                  version: health.version,
                  uptime: health.uptimeSeconds,
                })}
              {health.kind === 'error' && t('home.health.error')}
            </p>
          </section>
        </div>
      </main>
    </div>
  );
}
