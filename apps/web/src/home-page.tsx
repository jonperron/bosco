import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { apiClient } from './api';
import AuthPanel from './auth-panel';
import BudgetPanel from './budget/budget-panel';
import RenewalsCard from './budget/renewals-card';
import DoraPanel from './dora/dora-panel';
import type { Account } from './auth-panel';
import PlanBuilderPanel from './career/plan-builder-panel';
import ManagerKeyPanel from './crypto/manager-key-panel';
import FeedsPanel from './feeds/feeds-panel';
import UnreadCard from './feeds/unread-card';
import { pageOf, personIdOf, useCurrentHash } from './current-page';
import type { Page } from './current-page';
import { loadEnabledModules } from './modules-api';
import LanguageSwitch from './language-switch';
import PeoplePanel from './people/people-panel';
import PersonPage from './people/person-page';
import Sidebar from './sidebar';
import { restoreReturnHash } from './silent-sign-in';
import { SurveyAttentionCard, useSurveyAttention } from './surveys/survey-attention';
import SurveysPanel from './surveys/surveys-panel';
import TasksPanel from './tasks/tasks-panel';
import TodayTasksCard from './tasks/today-tasks-card';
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

/** The heading of every page but the today view, which greets the manager instead. */
const PAGE_TITLE: Readonly<Record<Exclude<Page, 'home'>, string>> = {
  people: 'people.title',
  person: 'people.page.title',
  teams: 'teams.title',
  tasks: 'tasks.title',
  surveys: 'surveys.title',
  budget: 'budget.title',
  dora: 'dora.title',
  feeds: 'feeds.title',
  'plan-builder': 'career.plan.title',
  settings: 'nav.settings',
};

/** What a module page says while the module list is still loading. */
const MODULE_LOADING = {
  'plan-builder': 'career.plan.loading',
  tasks: 'tasks.loading',
  surveys: 'surveys.loading',
  budget: 'budget.loading',
  dora: 'dora.loading',
  feeds: 'feeds.loading',
} as const;

function firstNameOf(displayName: string): string {
  return displayName.trim().split(/\s+/)[0] ?? displayName;
}

export default function HomePage() {
  const { t, i18n } = useTranslation();
  const [health, setHealth] = useState<HealthState>({ kind: 'loading' });
  const [account, setAccount] = useState<Account | null>(null);
  const signedIn = account !== null;
  // null until the enabled modules are known.
  const [modules, setModules] = useState<string[] | null>(null);
  const hash = useCurrentHash();
  const currentPage = pageOf(hash);
  const personId = personIdOf(hash);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const previousPage = useRef<Page | null>(null);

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

  // After a silent re-sign-in, back to the page the manager was on.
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

  const careerEnabled = signedIn && modules !== null && modules.includes('career');
  const tasksEnabled = signedIn && modules !== null && modules.includes('tasks');
  const surveysEnabled = signedIn && modules !== null && modules.includes('surveys');
  const budgetEnabled = signedIn && modules !== null && modules.includes('budget');
  const doraEnabled = signedIn && modules !== null && modules.includes('dora');
  const feedsEnabled = signedIn && modules !== null && modules.includes('feeds');
  // Signed out, every hash shows the home page with the sign-in card; the hash stays, so
  // signing in lands there. The plan builder page only exists while the career module runs:
  // it falls back to home once the module list says so, not while it is still loading.
  const shown: Page =
    !signedIn ||
    (currentPage === 'plan-builder' && modules !== null && !careerEnabled) ||
    (currentPage === 'tasks' && modules !== null && !tasksEnabled) ||
    (currentPage === 'surveys' && modules !== null && !surveysEnabled) ||
    (currentPage === 'budget' && modules !== null && !budgetEnabled) ||
    (currentPage === 'dora' && modules !== null && !doraEnabled) ||
    (currentPage === 'feeds' && modules !== null && !feedsEnabled)
      ? 'home'
      : currentPage;

  // A new page is a new screen for assistive technology: focus moves to its heading. Not on
  // the first render, where focus belongs to the browser (StrictMode's second run included).
  useEffect(() => {
    const first = previousPage.current === null;
    if (previousPage.current === shown) return;
    previousPage.current = shown;
    if (!first) headingRef.current?.focus();
  }, [shown]);
  // The account card, language and health: the settings page, or all a signed-out visitor sees.
  const settingsShown = !signedIn || shown === 'settings';
  const surveyAttention = useSurveyAttention(shown === 'home' && surveysEnabled);
  const pageTitle = shown === 'home' ? null : t(PAGE_TITLE[shown]);
  const greets = pageTitle === null;

  // A person's page belongs to People in the sidebar.
  return (
    <div className="app-shell">
      <Sidebar
        account={account}
        budgetEnabled={budgetEnabled}
        careerEnabled={careerEnabled}
        doraEnabled={doraEnabled}
        feedsEnabled={feedsEnabled}
        tasksEnabled={tasksEnabled}
        surveysEnabled={surveysEnabled}
        currentPage={shown === 'person' ? 'people' : shown}
      />
      <main id="home" className="app-main">
        <header>
          {greets && <p className="today-date">{dateLine}</p>}
          {/* A panel page's card already shows its title: its h1 is for assistive technology. */}
          <h1
            ref={headingRef}
            tabIndex={-1}
            className={greets || shown === 'settings' ? undefined : 'visually-hidden'}
          >
            {/* Local mode's account is a placeholder ("Local manager"), not a person to greet. */}
            {pageTitle ??
              (account === null || account.mode === 'local'
                ? greeting
                : t('today.greetingWithName', {
                    greeting,
                    name: firstNameOf(account.displayName),
                  }))}
          </h1>
        </header>

        {shown === 'home' && careerEnabled && (
          <TodayCards surveys={surveysEnabled ? surveyAttention : []} />
        )}
        {shown === 'home' &&
          (tasksEnabled || (surveysEnabled && !careerEnabled) || budgetEnabled || feedsEnabled) && (
            <div className="app-cards">
              {tasksEnabled && <TodayTasksCard />}
              {surveysEnabled && !careerEnabled && (
                <SurveyAttentionCard attention={surveyAttention} />
              )}
              {budgetEnabled && <RenewalsCard />}
              {feedsEnabled && <UnreadCard />}
            </div>
          )}

        {/* One page at a time. AuthPanel keeps its slot on every page, only hidden: moving or
            unmounting it would lose the session state it owns. */}
        <div className="app-cards">
          {shown === 'people' && <PeoplePanel />}
          {shown === 'person' && personId !== null && (
            <PersonPage
              personId={personId}
              careerEnabled={careerEnabled}
              notesEnabled={modules?.includes('example-notes') ?? false}
            />
          )}
          {shown === 'tasks' && tasksEnabled && <TasksPanel />}
          {shown === 'surveys' && surveysEnabled && <SurveysPanel />}
          {shown === 'budget' && budgetEnabled && <BudgetPanel careerEnabled={careerEnabled} />}
          {shown === 'dora' && doraEnabled && <DoraPanel />}
          {shown === 'feeds' && feedsEnabled && <FeedsPanel />}
          {(shown === 'plan-builder' ||
            shown === 'tasks' ||
            shown === 'surveys' ||
            shown === 'budget' ||
            shown === 'dora' ||
            shown === 'feeds') &&
            modules === null && <p role="status">{t(MODULE_LOADING[shown])}</p>}
          {shown === 'plan-builder' && careerEnabled && <PlanBuilderPanel />}
          {shown === 'teams' && <TeamsPanel careerEnabled={careerEnabled} />}
          <div className="app-slot" hidden={!settingsShown}>
            <AuthPanel onAccountChange={setAccount} />
          </div>
          {shown === 'settings' && <ManagerKeyPanel />}
          {settingsShown && <SettingsCards health={health} />}
        </div>
      </main>
    </div>
  );
}

/** Language and service health, at the end of the settings page. */
function SettingsCards({ health }: { health: HealthState }) {
  const { t } = useTranslation();

  return (
    <>
      <section>
        <h2>{t('home.language')}</h2>
        <div>
          <LanguageSwitch />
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
    </>
  );
}
