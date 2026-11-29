import { useTranslation } from 'react-i18next';

import type { Problem } from './people-api';

export type Action = 'list' | 'create' | 'edit' | 'handover';

/** The alert for a failed action: the action's own wording first, else the shared one. */
export default function ProblemMessage({ action, problem }: { action: Action; problem: Problem }) {
  const { t } = useTranslation();
  return (
    <p role="alert">{t([`people.${action}.problem.${problem}`, `people.problem.${problem}`])}</p>
  );
}
