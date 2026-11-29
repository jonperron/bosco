import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { Problem } from '../people/people-api';
import ProblemMessage from '../people/problem-message';
import { createManagerKey, loadManagerKey } from './manager-key-api';
import type { ManagerKeyState } from './manager-key-api';

/**
 * "Encryption key": creates the signed-in manager's key and shows their recovery key once. The
 * recovery key lives only in this component's state, gone once dismissed or unmounted.
 */
export default function ManagerKeyPanel() {
  const { t } = useTranslation();
  const [state, setState] = useState<ManagerKeyState | null>(null);
  const [recoveryKey, setRecoveryKey] = useState<string | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [creating, setCreating] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);

  // Only the latest load may set the state: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadManagerKey();
    if (load === latestLoad.current) setState(loaded);
  }, []);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  const create = async () => {
    setProblem(null);
    setCreating(true);
    const created = await createManagerKey();
    setCreating(false);
    if (created.kind === 'created') {
      setRecoveryKey(created.recoveryKey);
      setState({ kind: 'loaded', status: { hasKey: true, encryptionAvailable: true } });
    } else {
      setProblem(created.problem);
      await reload();
    }
  };

  const status = state?.kind === 'loaded' ? state.status : null;

  return (
    <section id="encryption-key">
      <h2 ref={heading} tabIndex={-1}>
        {t('managerKey.title')}
      </h2>
      <p role="status">{state === null ? t('managerKey.loading') : ''}</p>
      {state?.kind === 'failed' && (
        <>
          <ProblemMessage scope="managerKey" action="list" problem={state.problem} />
          <button
            type="button"
            onClick={() => {
              setState(null);
              heading.current?.focus(); // the button is about to unmount
              void reload();
            }}
          >
            {t('managerKey.retry')}
          </button>
        </>
      )}
      {problem !== null && <ProblemMessage scope="managerKey" action="create" problem={problem} />}
      {recoveryKey !== null && (
        <div>
          {/* Only the warning is announced: a screen reader does not read the secret aloud. */}
          <p role="alert">
            <strong>{t('managerKey.recovery.saveNow')}</strong>
          </p>
          <p>
            <code className="recovery-key">{recoveryKey}</code>
          </p>
          <button type="button" onClick={() => setRecoveryKey(null)}>
            {t('managerKey.recovery.saved')}
          </button>
        </div>
      )}
      {status !== null && recoveryKey === null && status.hasKey && <p>{t('managerKey.ready')}</p>}
      {status !== null && !status.hasKey && !status.encryptionAvailable && (
        <p>{t('managerKey.unavailable')}</p>
      )}
      {status !== null && !status.hasKey && status.encryptionAvailable && (
        <>
          <p>{t('managerKey.explain')}</p>
          <button type="button" disabled={creating} onClick={() => void create()}>
            {t('managerKey.create')}
          </button>
        </>
      )}
    </section>
  );
}
