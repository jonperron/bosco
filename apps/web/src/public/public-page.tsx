import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

import LanguageSwitch from '../language-switch';

const TOKEN_FRAGMENT = /^#([A-Za-z0-9_-]{43})$/;

/**
 * `/s`, or a path under it: a token link a person got by mail (`PUBLIC_URL/s#<token>`), served
 * without the app shell. Old or broken `/s/...` links get the public page too, never the app.
 */
export function isPublicPath(pathname: string): boolean {
  return pathname === '/s' || pathname.startsWith('/s/');
}

/**
 * The token of a link's fragment (`window.location.hash`); null when it is not one the API could
 * have made. The fragment never reaches a server or a proxy log: a form posts the token in the
 * request body, never in a path or query string.
 */
export function publicTokenFromHash(hash: string): string | null {
  return TOKEN_FRAGMENT.exec(hash)?.[1] ?? null;
}

/**
 * The frame of a public page: no sidebar, no session, no sign-in. A module's public form
 * (Surveys) renders inside it; `switchable` false hides the language switch once the form's own
 * language rules the page.
 */
export function PublicShell({
  children,
  switchable = true,
}: {
  children: ReactNode;
  switchable?: boolean;
}) {
  const { t } = useTranslation();
  // "Bosco" is the brand: invariant across locales.
  return (
    <main className="app-main public-page">
      <header>
        <p className="today-date">Bosco</p>
        {switchable && (
          <nav aria-label={t('public.language')}>
            <LanguageSwitch />
          </nav>
        )}
      </header>
      {children}
    </main>
  );
}

/**
 * What a link that leads nowhere shows: the same words for an unknown, used, expired or closed
 * token, so the page tells nothing the API does not.
 */
export function InvalidLink() {
  const { t } = useTranslation();
  return (
    <section>
      <h1>{t('public.invalidTitle')}</h1>
      <p>{t('public.invalidLink')}</p>
    </section>
  );
}
