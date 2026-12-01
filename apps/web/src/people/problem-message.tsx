import { useTranslation } from 'react-i18next';

import type { EraseProblem } from './people-api';

export type Action =
  | 'list'
  | 'create'
  | 'edit'
  | 'handover'
  | 'export'
  | 'erase'
  | 'eraseSelf'
  | 'rename'
  | 'add'
  | 'remove';

interface ProblemMessageProps {
  /** The screen whose wording applies: `people`, `teams`, `managerKey` or `notes`. */
  scope?: 'people' | 'teams' | 'managerKey' | 'notes';
  action: Action;
  problem: EraseProblem;
  /** Retry-After of a 429: picks the wording that names the wait. */
  retryAfterSeconds?: number;
}

/** The alert for a failed action: the action's own wording first, else the shared one. */
export default function ProblemMessage({
  scope = 'people',
  action,
  problem,
  retryAfterSeconds,
}: ProblemMessageProps) {
  const { t } = useTranslation();
  const wait =
    retryAfterSeconds === undefined ? {} : { context: 'wait', seconds: retryAfterSeconds };
  return (
    <p role="alert">
      {t([`${scope}.${action}.problem.${problem}`, `${scope}.problem.${problem}`], wait)}
    </p>
  );
}
