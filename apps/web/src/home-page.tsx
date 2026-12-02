import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { apiClient } from './api';
import AuthPanel from './auth-panel';
import ManagerKeyPanel from './crypto/manager-key-panel';
import { changeLanguage } from './i18n';
import { loadEnabledModules } from './modules-api';
import type { SupportedLanguage } from './i18n';
import PeoplePanel from './people/people-panel';
import { restoreReturnHash } from './silent-sign-in';
import TeamsPanel from './teams/teams-panel';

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

export default function HomePage() {
  const { t, i18n } = useTranslation();
  const [health, setHealth] = useState<HealthState>({ kind: 'loading' });
  const [signedIn, setSignedIn] = useState(false);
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

  const switchLanguage = (language: SupportedLanguage) => {
    void changeLanguage(language);
  };

  // "Bosco" is the brand; Français/English are language autonyms — both
  // stay invariant across locales by convention, not by omission.
  return (
    <div className="app-shell">
      <nav className="app-nav" aria-label={t('nav.label')}>
        <span className="app-brand">Bosco</span>
        <ul>
          <li>
            {/* Every screen is a section of this one page: it stays the current page. */}
            <a href="#home" aria-current="page">
              {t('nav.home')}
            </a>
          </li>
          {signedIn && (
            <>
              <li>
                <a href="#people">{t('people.title')}</a>
              </li>
              <li>
                <a href="#teams">{t('teams.title')}</a>
              </li>
              <li>
                <a href="#encryption-key">{t('managerKey.title')}</a>
              </li>
            </>
          )}
        </ul>
      </nav>
      <main id="home" className="app-main">
        <header>
          <h1>Bosco</h1>
          <p>{t('home.tagline')}</p>
        </header>

        <div className="app-cards">
          <AuthPanel onSignedInChange={setSignedIn} />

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

          {signedIn && (
            <>
              <PeoplePanel
                notesEnabled={modules.includes('example-notes')}
                careerEnabled={modules.includes('career')}
              />
              <TeamsPanel careerEnabled={modules.includes('career')} />
              <ManagerKeyPanel />
            </>
          )}
        </div>
      </main>
    </div>
  );
}
