import { useEffect, useId, useRef, useState } from 'react';
import type { FormEvent, RefObject } from 'react';
import { useTranslation } from 'react-i18next';

import { useFormatDate } from '../career/use-format-date';
import { feedProblemText } from './feed-problem';
import { addFeed, changeFeed, deleteFeed, FETCH_ERRORS, refreshFeed } from './feeds-api';
import type { Feed, FeedFailure } from './feeds-api';

interface FeedManagerProps {
  feeds: Feed[];
  /** Reloads the feeds and the items after a write. */
  onChanged: () => void;
}

/** How long after a refresh is queued the page looks again for what it fetched. */
export const REFRESH_FOLLOW_UP_MS = 5000;

/** The feeds a manager follows: add by address, rename, pause, refresh and delete. */
export default function FeedManager({ feeds, onChanged }: FeedManagerProps) {
  const { t } = useTranslation();
  const headingId = useId();
  const urlId = useId();
  const [url, setUrl] = useState('');
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<FeedFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const urlInput = useRef<HTMLInputElement>(null);
  // shortcut: one follow-up reload after a refresh; a slower fetch shows at the next reload.
  const followUp = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(followUp.current), []);
  function reloadLater() {
    window.clearTimeout(followUp.current);
    followUp.current = window.setTimeout(onChanged, REFRESH_FOLLOW_UP_MS);
  }

  async function run(send: () => Promise<FeedFailure | null>, done?: string): Promise<boolean> {
    setBusy(true);
    setNotice(null);
    const outcome = await send();
    setBusy(false);
    setFailure(outcome);
    if (outcome === null && done !== undefined) setNotice(done);
    onChanged();
    return outcome === null;
  }

  async function add(event: FormEvent) {
    event.preventDefault();
    if (await run(() => addFeed(url.trim()), t('feeds.added'))) setUrl('');
  }

  return (
    <section className="feed-manager" aria-labelledby={headingId}>
      <h3 id={headingId}>{t('feeds.manage.title')}</h3>
      <form className="feed-add" aria-label={t('feeds.add.title')} onSubmit={(e) => void add(e)}>
        <label htmlFor={urlId}>{t('feeds.add.url')}</label>
        <input
          id={urlId}
          ref={urlInput}
          type="url"
          required
          maxLength={2000}
          value={url}
          onChange={(event) => setUrl(event.target.value)}
        />
        <button type="submit" disabled={busy}>
          {busy ? t('feeds.add.adding') : t('feeds.add.button')}
        </button>
      </form>
      {failure !== null && <p role="alert">{feedProblemText(t, failure)}</p>}
      {notice !== null && <p role="status">{notice}</p>}
      {feeds.length === 0 ? (
        <p>{t('feeds.manage.none')}</p>
      ) : (
        <ul className="feed-list">
          {feeds.map((feed) => (
            <FeedRow
              key={feed.id}
              feed={feed}
              busy={busy}
              run={run}
              onDeleted={() => urlInput.current?.focus()}
              onRefreshed={reloadLater}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

interface FeedRowProps {
  feed: Feed;
  busy: boolean;
  run: (send: () => Promise<FeedFailure | null>, done?: string) => Promise<boolean>;
  /** The row is gone: focus moves out of it. */
  onDeleted: () => void;
  /** A refresh was queued: its fetch lands a moment later. */
  onRefreshed: () => void;
}

/** One feed: its state, its last error, and its actions. */
function FeedRow({ feed, busy, run, onDeleted, onRefreshed }: FeedRowProps) {
  const { t } = useTranslation();
  const formatDate = useFormatDate();
  const titleId = useId();
  const [mode, setMode] = useState<'view' | 'rename' | 'confirm'>('view');
  const [title, setTitle] = useState(feed.title);
  const deleteButton = useRef<HTMLButtonElement>(null);
  const renameButton = useRef<HTMLButtonElement>(null);
  const lastError = FETCH_ERRORS.find((code) => code === feed.lastError);

  async function rename(event: FormEvent) {
    event.preventDefault();
    if (await run(() => changeFeed(feed.id, { title: title.trim() }))) backTo(renameButton);
  }

  async function refresh() {
    if (await run(() => refreshFeed(feed.id), t('feeds.refresh.queued'))) onRefreshed();
  }

  async function remove() {
    if (await run(() => deleteFeed(feed.id), t('feeds.delete.done'))) onDeleted();
  }

  // Back to the button that opened the step, once it is rendered again.
  function backTo(button: RefObject<HTMLButtonElement | null>) {
    setMode('view');
    requestAnimationFrame(() => button.current?.focus());
  }

  return (
    <li aria-labelledby={titleId}>
      <div className="feed-head">
        <strong id={titleId}>{feed.title}</strong>
        <span className="feed-meta">
          {feed.paused && `${t('feeds.paused')} · `}
          {t('feeds.unread', { count: feed.unreadCount })}
          {' · '}
          {feed.lastFetchedAt
            ? t('feeds.lastFetched', { date: formatDate(feed.lastFetchedAt) })
            : t('feeds.neverFetched')}
        </span>
      </div>
      <span className="feed-url">{feed.url}</span>
      {feed.lastError && (
        <p className="feed-error">
          {t('feeds.lastError', {
            reason: feedProblemText(t, {
              problem: lastError ?? 'failed',
              ...(typeof feed.lastErrorStatus === 'number'
                ? { httpStatus: feed.lastErrorStatus }
                : {}),
            }),
          })}
        </p>
      )}
      {mode === 'rename' && (
        <form
          className="feed-rename"
          aria-label={t('feeds.rename.form', { title: feed.title })}
          onSubmit={(event) => void rename(event)}
        >
          <label>
            {t('feeds.rename.label')}
            <input
              autoFocus
              required
              minLength={1}
              maxLength={200}
              value={title}
              onChange={(event) => setTitle(event.target.value)}
            />
          </label>
          <button type="submit" disabled={busy}>
            {t('feeds.save')}
          </button>
          <button type="button" onClick={() => backTo(renameButton)}>
            {t('feeds.cancel')}
          </button>
        </form>
      )}
      {mode === 'confirm' && (
        <div
          role="group"
          aria-label={t('feeds.delete.confirmTitle', { title: feed.title })}
          className="feed-actions"
          onKeyDown={(event) => {
            if (event.key === 'Escape') backTo(deleteButton);
          }}
        >
          <p>{t('feeds.delete.warning', { title: feed.title })}</p>
          <button type="button" disabled={busy} onClick={() => void remove()}>
            {t('feeds.delete.confirm')}
          </button>
          {/* Focus starts on Cancel, the safe choice. */}
          <button type="button" autoFocus onClick={() => backTo(deleteButton)}>
            {t('feeds.cancel')}
          </button>
        </div>
      )}
      {mode === 'view' && (
        <div className="feed-actions">
          <button
            ref={renameButton}
            type="button"
            disabled={busy}
            aria-label={t('feeds.rename.button', { title: feed.title })}
            onClick={() => {
              setTitle(feed.title);
              setMode('rename');
            }}
          >
            {t('feeds.rename.short')}
          </button>
          <button
            type="button"
            disabled={busy}
            aria-label={t(feed.paused ? 'feeds.resume' : 'feeds.pause', { title: feed.title })}
            onClick={() => void run(() => changeFeed(feed.id, { paused: !feed.paused }))}
          >
            {t(feed.paused ? 'feeds.resumeShort' : 'feeds.pauseShort')}
          </button>
          {!feed.paused && (
            <button
              type="button"
              disabled={busy}
              aria-label={t('feeds.refresh.button', { title: feed.title })}
              onClick={() => void refresh()}
            >
              {t('feeds.refresh.short')}
            </button>
          )}
          <button
            ref={deleteButton}
            type="button"
            disabled={busy}
            aria-label={t('feeds.delete.button', { title: feed.title })}
            onClick={() => setMode('confirm')}
          >
            {t('feeds.delete.short')}
          </button>
        </div>
      )}
    </li>
  );
}
