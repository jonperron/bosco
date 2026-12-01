import { useTranslation } from 'react-i18next';

import type { Problem } from './people-api';

export type Action =
  'list' | 'create' | 'edit' | 'handover' | 'export' | 'rename' | 'add' | 'remove';

interface ProblemMessageProps {
  /** The screen whose wording applies: `people`, `teams`, `managerKey` or `notes`. */
  scope?: 'people' | 'teams' | 'managerKey' | 'notes';
  action: Action;
  problem: Problem;
}

/** The alert for a failed action: the action's own wording first, else the shared one. */
export default function ProblemMessage({ scope = 'people', action, problem }: ProblemMessageProps) {
  const { t } = useTranslation();
  return (
    <p role="alert">
      {t([`${scope}.${action}.problem.${problem}`, `${scope}.problem.${problem}`])}
    </p>
  );
}
