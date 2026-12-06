import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

import type { Account } from './auth-panel';
import type { Page } from './current-page';
import { initialsOf } from './initials';

/** A 24x24 stroke icon, decorative: the text beside it carries the meaning. */
function Icon({ size, children }: { size: number; children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

interface SidebarProps {
  account: Account | null;
  /** The budget module runs: its Budget screen is listed. */
  budgetEnabled?: boolean;
  /** The dora module runs: its DORA screen is listed. */
  doraEnabled?: boolean;
  /** The feeds module runs: its Feeds screen is listed. */
  feedsEnabled?: boolean;
  /** The career module runs: its Career & training screens are listed. */
  careerEnabled?: boolean;
  /** The page on screen: its link is marked current. */
  currentPage?: Page;
  /** The tasks module runs: its Tasks screen is listed. */
  tasksEnabled?: boolean;
  /** The surveys module runs: its Surveys screen is listed. */
  surveysEnabled?: boolean;
}

/** Marks the link to the page on screen for assistive technology and the highlight. */
function current(page: Page, currentPage: Page): { 'aria-current'?: 'page' } {
  return page === currentPage ? { 'aria-current': 'page' } : {};
}

/** The navy sidebar: brand, the screens that exist, and the signed-in manager at the bottom. */
export default function Sidebar({
  account,
  budgetEnabled = false,
  careerEnabled = false,
  doraEnabled = false,
  feedsEnabled = false,
  currentPage = 'home',
  tasksEnabled = false,
  surveysEnabled = false,
}: SidebarProps) {
  const { t } = useTranslation();

  // "bosco" is the brand: it stays invariant across locales.
  return (
    <nav className="app-nav" aria-label={t('nav.label')}>
      <span className="app-brand">
        <Icon size={26}>
          <circle cx="12" cy="5" r="2" />
          <path d="M12 7v14M5 12H3a9 9 0 0 0 18 0h-2" />
        </Icon>
        bosco
      </span>
      <ul>
        <li>
          <a href="#home" {...current('home', currentPage)}>
            <Icon size={18}>
              <rect x="3" y="4" width="18" height="17" rx="2" />
              <path d="M3 9h18M8 2v4M16 2v4" />
            </Icon>
            {t('nav.home')}
          </a>
        </li>
        {account !== null && (
          <>
            <li>
              <a href="#people" {...current('people', currentPage)}>
                <Icon size={18}>
                  <circle cx="9" cy="8" r="4" />
                  <path d="M2 21a7 7 0 0 1 14 0M17 4a4 4 0 0 1 0 8M22 21a7 7 0 0 0-4-6" />
                </Icon>
                {t('people.title')}
              </a>
            </li>
            <li>
              <a href="#teams" {...current('teams', currentPage)}>
                <Icon size={18}>
                  <path d="M4 20V10M10 20V4M16 20v-7M22 20H2" />
                </Icon>
                {t('teams.title')}
              </a>
            </li>
            {tasksEnabled && (
              <li>
                <a href="#tasks" {...current('tasks', currentPage)}>
                  <Icon size={18}>
                    <path d="M9 11l3 3 8-8M20 12v7a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h9" />
                  </Icon>
                  {t('tasks.title')}
                </a>
              </li>
            )}
            {surveysEnabled && (
              <li>
                <a href="#surveys" {...current('surveys', currentPage)}>
                  <Icon size={18}>
                    <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
                  </Icon>
                  {t('surveys.title')}
                </a>
              </li>
            )}
            {budgetEnabled && (
              <li>
                <a href="#budget" {...current('budget', currentPage)}>
                  <Icon size={18}>
                    <rect x="2" y="6" width="20" height="13" rx="2" />
                    <path d="M2 10h20M6 15h4" />
                  </Icon>
                  {t('budget.title')}
                </a>
              </li>
            )}
            {doraEnabled && (
              <li>
                <a href="#dora" {...current('dora', currentPage)}>
                  <Icon size={18}>
                    <path d="M3 12h4l3-8 4 16 3-8h4" />
                  </Icon>
                  {t('dora.title')}
                </a>
              </li>
            )}
            {feedsEnabled && (
              <li>
                <a href="#feeds" {...current('feeds', currentPage)}>
                  <Icon size={18}>
                    <path d="M4 11a9 9 0 0 1 9 9M4 4a16 16 0 0 1 16 16" />
                    <circle cx="5" cy="19" r="1" />
                  </Icon>
                  {t('feeds.title')}
                </a>
              </li>
            )}
            {careerEnabled && (
              <li>
                <a href="#plan-builder" {...current('plan-builder', currentPage)}>
                  <Icon size={18}>
                    <path d="M4 20 10 14l4 4 6-8M14 10h6v6" />
                  </Icon>
                  {t('career.plan.title')}
                </a>
              </li>
            )}
            <li>
              <a href="#settings" {...current('settings', currentPage)}>
                <Icon size={18}>
                  <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12" />
                  <circle cx="16" cy="6" r="2" />
                  <circle cx="10" cy="12" r="2" />
                  <circle cx="18" cy="18" r="2" />
                </Icon>
                {t('nav.settings')}
              </a>
            </li>
          </>
        )}
      </ul>
      {account !== null && (
        <div className="app-manager">
          <span className="app-avatar" aria-hidden="true">
            {initialsOf(account.displayName)}
          </span>
          <span>
            {account.displayName}
            <br />
            <span className="app-manager-detail">{account.email}</span>
          </span>
        </div>
      )}
    </nav>
  );
}
