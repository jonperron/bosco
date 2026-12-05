import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

import LanguageSwitch from '../language-switch';

const TOKEN_PATH = /^\/s\/([A-Za-z0-9_-]{43})\/?$/;

/**
 * A path under `/s/`: a token link a person got by mail, served without the app shell. Looser
 * than `publicTokenFromPath` on purpose: a broken link still gets the public page, never the app.
 */
export function isPublicPath(pathname: string): boolean {
  return pathname.startsWith('/s/');
}

/** The token of a `/s/<token>` path; null when it is not one the API could have made. */
export function publicTokenFromPath(pathname: string): string | null {
  return TOKEN_PATH.exec(pathname)?.[1] ?? null;
}

/**
 * The frame of a public page: no sidebar, no session, no sign-in. A module's public form
 * (Surveys) renders inside it.
 */
export function PublicShell({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  // "Bosco" is the brand: invariant across locales.
  return (
    <main className="app-main public-page">
      <header>
        <p className="today-date">Bosco</p>
        <nav aria-label={t('public.language')}>
          <LanguageSwitch />
        </nav>
      </header>
      {children}
    </main>
  );
}

/**
 * What `/s/<token>` shows until a module serves a form for it: the link leads nowhere. Surveys
 * replaces it, reading the token with `publicTokenFromPath`.
 */
export default function PublicPage() {
  const { t } = useTranslation();
  return (
    <PublicShell>
      <section>
        <h1>{t('public.invalidTitle')}</h1>
        <p>{t('public.invalidLink')}</p>
      </section>
    </PublicShell>
  );
}
