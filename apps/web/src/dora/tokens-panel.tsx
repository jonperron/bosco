import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { Loaded, Problem } from '../people/people-api';
import { createToken, loadTokens, revokeToken } from './dora-api';
import type { CreatedToken, Token } from './dora-api';
import Failure from './failure';
import { formatMoment } from './format';
import { GITHUB_ACTIONS_STEP, curlSnippet } from './snippets';

/** The ingest tokens of one team: create one (shown once), list them, revoke one. */
export default function TokensPanel({ teamId }: { teamId: string }) {
  const { t, i18n } = useTranslation();
  const headingId = useId();
  const [tokens, setTokens] = useState<Loaded<Token[]> | null>(null);
  const [label, setLabel] = useState('');
  const [sending, setSending] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [created, setCreated] = useState<CreatedToken | null>(null);
  const [revoking, setRevoking] = useState<Token | null>(null);

  // Only the latest load may land: a late answer for another team is dropped.
  const latestLoad = useRef(0);
  // The team on screen: a create or revoke of another team must not reload over it.
  const shownTeam = useRef(teamId);
  const reload = useCallback(async () => {
    if (shownTeam.current !== teamId) return;
    const current = ++latestLoad.current;
    const loaded = await loadTokens(teamId);
    if (current === latestLoad.current) setTokens(loaded);
  }, [teamId]);

  useEffect(() => {
    shownTeam.current = teamId;
    setTokens(null);
    setCreated(null);
    setRevoking(null);
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload, teamId]);

  async function create(event: FormEvent) {
    event.preventDefault();
    setSending(true);
    setProblem(null);
    const answer = await createToken(teamId, label.trim());
    setSending(false);
    if (answer.kind === 'failed') {
      setProblem(answer.problem);
      return;
    }
    setCreated(answer.value);
    setLabel('');
    void reload();
  }

  return (
    <section aria-labelledby={headingId}>
      <h3 id={headingId}>{t('dora.tokens.title')}</h3>
      <p>{t('dora.tokens.intro')}</p>
      <form className="dora-form" onSubmit={(event) => void create(event)}>
        <label>
          {t('dora.tokens.label')}
          <input
            required
            maxLength={100}
            value={label}
            onChange={(event) => setLabel(event.target.value)}
          />
        </label>
        <button type="submit" disabled={sending || label.trim() === ''}>
          {t('dora.tokens.create')}
        </button>
        {problem !== null && <p role="alert">{t(`dora.problem.${problem}`)}</p>}
      </form>
      {created !== null && <CreatedTokenView created={created} onDone={() => setCreated(null)} />}
      {tokens === null && <p role="status">{t('dora.tokens.loading')}</p>}
      {tokens?.kind === 'failed' && <Failure problem={tokens.problem} onRetry={reload} />}
      {tokens?.kind === 'loaded' && tokens.value.length === 0 && <p>{t('dora.tokens.none')}</p>}
      {tokens?.kind === 'loaded' && tokens.value.length > 0 && (
        <table className="dora-rows" aria-label={t('dora.tokens.title')}>
          <thead>
            <tr>
              <th scope="col">{t('dora.tokens.label')}</th>
              <th scope="col">{t('dora.tokens.createdAt')}</th>
              <th scope="col">{t('dora.tokens.lastUsedAt')}</th>
              <th scope="col">
                <span className="visually-hidden">{t('dora.tokens.actions')}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {tokens.value.map((token) => (
              <tr key={token.id}>
                <th scope="row">{token.label}</th>
                <td>{formatMoment(token.createdAt, i18n.language)}</td>
                <td>
                  {token.lastUsedAt == null
                    ? t('dora.tokens.never')
                    : formatMoment(token.lastUsedAt, i18n.language)}
                </td>
                <td>
                  <button
                    type="button"
                    aria-label={t('dora.tokens.revoke', { label: token.label })}
                    onClick={() => setRevoking(token)}
                  >
                    {t('dora.tokens.revokeButton')}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {revoking !== null && (
        <RevokeConfirm
          key={revoking.id}
          token={revoking}
          onCancel={() => setRevoking(null)}
          onRevoked={() => {
            setRevoking(null);
            void reload();
          }}
        />
      )}
    </section>
  );
}

/** The new token, its only showing: copy it now, with a curl try and a CI step. */
function CreatedTokenView({ created, onDone }: { created: CreatedToken; onDone: () => void }) {
  const { t } = useTranslation();
  const headingId = useId();
  const [copied, setCopied] = useState('');
  const curl = curlSnippet(window.location.origin, created.token, new Date());

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(t('dora.tokens.copied'));
    } catch {
      // No clipboard (insecure context, denied): the text stays selectable in its field.
      setCopied(t('dora.tokens.copyFailed'));
    }
  }

  const snippets = [
    { name: 'token', text: created.token, rows: 1 },
    { name: 'curl', text: curl, rows: 4 },
    { name: 'githubActions', text: GITHUB_ACTIONS_STEP, rows: 12 },
  ] as const;

  return (
    <section className="dora-created" aria-labelledby={headingId}>
      <h4 id={headingId}>{t('dora.tokens.createdTitle', { label: created.label })}</h4>
      <p>{t('dora.tokens.once')}</p>
      {snippets.map((snippet) => (
        <div key={snippet.name} className="dora-snippet">
          <textarea
            readOnly
            spellCheck={false}
            rows={snippet.rows}
            aria-label={t(`dora.tokens.snippet.${snippet.name}`)}
            value={snippet.text}
          />
          <button type="button" onClick={() => void copy(snippet.text)}>
            {t(`dora.tokens.copy.${snippet.name}`)}
          </button>
        </div>
      ))}
      <p>{t('dora.tokens.secrets')}</p>
      <p role="status">{copied}</p>
      <button type="button" onClick={onDone}>
        {t('dora.tokens.done')}
      </button>
    </section>
  );
}

interface RevokeConfirmProps {
  token: Token;
  onCancel: () => void;
  onRevoked: () => void;
}

/** The confirm step of a revoke. Focus starts on Cancel, the safe choice; Escape cancels. */
function RevokeConfirm({ token, onCancel, onRevoked }: RevokeConfirmProps) {
  const { t } = useTranslation();
  const titleId = useId();
  const cancelButton = useRef<HTMLButtonElement>(null);
  const [sending, setSending] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);

  // On open, and after each failed try: the disabled buttons dropped focus while sending.
  useEffect(() => {
    cancelButton.current?.focus();
  }, [sending]);

  async function confirm() {
    setSending(true);
    const failed = await revokeToken(token.id);
    // Already revoked (a lost answer, or another tab): the goal is met, the list catches up.
    if (failed === null || failed === 'notFound') {
      onRevoked();
      return;
    }
    setSending(false);
    setProblem(failed);
  }

  return (
    <div
      role="group"
      aria-labelledby={titleId}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && !sending) onCancel();
      }}
    >
      <p id={titleId}>{t('dora.tokens.revokeQuestion', { label: token.label })}</p>
      <button type="button" disabled={sending} onClick={() => void confirm()}>
        {t('dora.tokens.revokeConfirm')}
      </button>
      <button type="button" ref={cancelButton} disabled={sending} onClick={onCancel}>
        {t('dora.tokens.cancel')}
      </button>
      {problem !== null && <p role="alert">{t(`dora.problem.${problem}`)}</p>}
    </div>
  );
}
