import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { Problem } from '../people/people-api';
import ProblemMessage from '../people/problem-message';
import { createManagerKey, loadManagerKey } from './manager-key-api';
import type { ManagerKeyState } from './manager-key-api';

/** "Encryption key": whether the signed-in manager has a key, and its creation. */
export default function ManagerKeyPanel() {
  const { t } = useTranslation();
  const [state, setState] = useState<ManagerKeyState | null>(null);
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
    const failed = await createManagerKey();
    setCreating(false);
    if (failed === null) {
      setState({ kind: 'loaded', status: { hasKey: true, encryptionAvailable: true } });
    } else {
      setProblem(failed);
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
      {status !== null && status.hasKey && <p>{t('managerKey.ready')}</p>}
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
