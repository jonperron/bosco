import { useTranslation } from 'react-i18next';

import type { Problem } from '../people/people-api';

/** A failed load: what went wrong, and a way to try again. */
export default function Failure({
  problem,
  onRetry,
}: {
  problem: Problem;
  onRetry: () => void | Promise<void>;
}) {
  const { t } = useTranslation();
  return (
    <>
      <p role="alert">{t(`dora.problem.${problem}`)}</p>
      <button type="button" onClick={() => void onRetry()}>
        {t('dora.retry')}
      </button>
    </>
  );
}
