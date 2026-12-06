import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useFormatDate } from '../career/use-format-date';
import FeedManager from './feed-manager';
import { feedProblemText } from './feed-problem';
import { loadFeeds, loadUnreadItems, markRead } from './feeds-api';
import type { Feed, FeedFailure, Item, Loaded } from './feeds-api';

// Only web links open: a feed could carry a javascript: or data: address.
const SAFE_LINK = /^https?:\/\//i;

/** The Feeds screen: the unread items, newest first, and the feeds they come from. */
export default function FeedsPanel() {
  const { t } = useTranslation();
  const formatDate = useFormatDate();
  const headingId = useId();
  const readingId = useId();
  const filterId = useId();
  const [feeds, setFeeds] = useState<Loaded<Feed[]> | null>(null);
  const [items, setItems] = useState<Loaded<Item[]> | null>(null);
  // null: every feed.
  const [filter, setFilter] = useState<string | null>(null);
  const [failure, setFailure] = useState<FeedFailure | null>(null);
  const [busy, setBusy] = useState(false);

  // Only the latest load may land: a late answer of an older one is dropped.
  const latestFeeds = useRef(0);
  const reloadFeeds = useCallback(async () => {
    const current = ++latestFeeds.current;
    const loaded = await loadFeeds();
    if (current === latestFeeds.current) setFeeds(loaded);
  }, []);

  const latestItems = useRef(0);
  const reloadItems = useCallback(async (feed: string | null) => {
    const current = ++latestItems.current;
    const loaded = await loadUnreadItems(feed);
    if (current === latestItems.current) setItems(loaded);
  }, []);

  useEffect(() => {
    void reloadFeeds();
    return () => {
      latestFeeds.current += 1;
    };
  }, [reloadFeeds]);

  // A new pick blanks the list; a reload after a write keeps it on screen until it lands.
  useEffect(() => {
    setItems(null);
    void reloadItems(filter);
    return () => {
      latestItems.current += 1;
    };
  }, [filter, reloadItems]);

  // A deleted feed leaves the filter: back to every feed.
  useEffect(() => {
    if (filter === null || feeds?.kind !== 'loaded') return;
    if (!feeds.value.some((feed) => feed.id === filter)) setFilter(null);
  }, [feeds, filter]);

  // The filter on screen when a reload runs, not when the write that asked for it started.
  // Synced after each commit: read it only after an await or a timer, as reloadAll is.
  const filterNow = useRef(filter);
  useEffect(() => {
    filterNow.current = filter;
  }, [filter]);
  const reloadAll = useCallback(() => {
    void reloadFeeds();
    void reloadItems(filterNow.current);
  }, [reloadFeeds, reloadItems]);

  async function mark(target: { ids: string[] } | { feed: string }) {
    setBusy(true);
    const outcome = await markRead(target);
    setBusy(false);
    setFailure(outcome);
    reloadAll();
  }

  const feedList = feeds?.kind === 'loaded' ? feeds.value : [];
  const unread = items?.kind === 'loaded' ? items.value : [];

  return (
    <section id="feeds" aria-labelledby={headingId}>
      <div className="card-head">
        <h2 id={headingId}>{t('feeds.title')}</h2>
      </div>

      {feeds === null && <p role="status">{t('feeds.loading')}</p>}
      {feeds?.kind === 'failed' && (
        <>
          <p role="alert">{feedProblemText(t, feeds.failure)}</p>
          <button type="button" onClick={reloadAll}>
            {t('feeds.retry')}
          </button>
        </>
      )}

      {feeds?.kind === 'loaded' && (
        <>
          <section className="feed-reading" aria-labelledby={readingId}>
            <h3 id={readingId}>{t('feeds.reading.title')}</h3>
            <div className="feed-filter">
              <label htmlFor={filterId}>{t('feeds.reading.filter')}</label>
              <select
                id={filterId}
                // A mark in flight would land its answer under another feed.
                disabled={busy}
                value={filter ?? ''}
                onChange={(event) => {
                  setFailure(null);
                  setFilter(event.target.value === '' ? null : event.target.value);
                }}
              >
                <option value="">{t('feeds.reading.all')}</option>
                {feedList.map((feed) => (
                  <option key={feed.id} value={feed.id}>
                    {t('feeds.reading.option', { title: feed.title, count: feed.unreadCount })}
                  </option>
                ))}
              </select>
              {unread.length > 0 && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void mark(
                      filter === null ? { ids: unread.map((item) => item.id) } : { feed: filter },
                    )
                  }
                >
                  {filter === null
                    ? t('feeds.reading.allRead')
                    : t('feeds.reading.feedRead', {
                        title: feedList.find((feed) => feed.id === filter)?.title ?? '',
                      })}
                </button>
              )}
            </div>
            {failure !== null && <p role="alert">{feedProblemText(t, failure)}</p>}
            {items === null && <p role="status">{t('feeds.reading.loading')}</p>}
            {items?.kind === 'failed' && (
              <>
                <p role="alert">{feedProblemText(t, items.failure)}</p>
                <button
                  type="button"
                  onClick={() => {
                    setItems(null);
                    void reloadItems(filter);
                  }}
                >
                  {t('feeds.retry')}
                </button>
              </>
            )}
            {items?.kind === 'loaded' && unread.length === 0 && (
              <p>{feedList.length === 0 ? t('feeds.reading.noFeed') : t('feeds.reading.none')}</p>
            )}
            {unread.length > 0 && (
              <ul className="feed-items">
                {unread.map((item) => (
                  <li key={item.id}>
                    <article aria-label={item.title}>
                      <h4>
                        {/* The link comes from a feed: a new tab, with no opener nor referrer. */}
                        {!item.link || !SAFE_LINK.test(item.link) ? (
                          item.title
                        ) : (
                          <a href={item.link} target="_blank" rel="noopener noreferrer">
                            {item.title}
                          </a>
                        )}
                      </h4>
                      <p className="feed-meta">
                        {item.feedTitle}
                        {item.publishedAt ? ` · ${formatDate(item.publishedAt)}` : ''}
                      </p>
                      {/* Plain text from the API, rendered as text: never as HTML. */}
                      {item.summary !== '' && <p className="feed-summary">{item.summary}</p>}
                      <button
                        type="button"
                        disabled={busy}
                        aria-label={t('feeds.reading.markRead', { title: item.title })}
                        onClick={() => void mark({ ids: [item.id] })}
                      >
                        {t('feeds.reading.markReadShort')}
                      </button>
                    </article>
                  </li>
                ))}
              </ul>
            )}
          </section>
          <FeedManager feeds={feedList} onChanged={reloadAll} />
        </>
      )}
    </section>
  );
}
