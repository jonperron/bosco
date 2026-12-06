import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { loadFeeds } from './feeds-api';

type Load = { kind: 'loaded'; unread: number } | { kind: 'failed' };

/** The home page card of the feeds module: how many items wait to be read. */
export default function UnreadCard() {
  const { t } = useTranslation();
  const headingId = useId();
  const [load, setLoad] = useState<Load | null>(null);

  // Only the latest load may land: a late answer of an older one is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const current = ++latestLoad.current;
    setLoad(null);
    const feeds = await loadFeeds();
    if (current !== latestLoad.current) return;
    setLoad(
      feeds.kind === 'failed'
        ? { kind: 'failed' }
        : { kind: 'loaded', unread: feeds.value.reduce((sum, feed) => sum + feed.unreadCount, 0) },
    );
  }, []);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  return (
    <section aria-labelledby={headingId}>
      <header className="card-head">
        <h2 id={headingId}>{t('feeds.card.title')}</h2>
        <a href="#feeds">{t('feeds.title')}</a>
      </header>
      {load === null && <p role="status">{t('feeds.loading')}</p>}
      {load?.kind === 'failed' && (
        <>
          <p role="alert">{t('feeds.card.failed')}</p>
          <button type="button" onClick={() => void reload()}>
            {t('feeds.retry')}
          </button>
        </>
      )}
      {load?.kind === 'loaded' && load.unread === 0 && <p>{t('feeds.card.none')}</p>}
      {load?.kind === 'loaded' && load.unread > 0 && (
        <ul className="today-attention">
          <li className="today-warning">
            <a href="#feeds">{t('feeds.card.unread', { count: load.unread })}</a>
          </li>
        </ul>
      )}
    </section>
  );
}
