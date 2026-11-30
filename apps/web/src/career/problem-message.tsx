import { useTranslation } from 'react-i18next';

import type { CareerProblem } from './one-on-ones-api';

/** The alert for a failed 1:1 action, from the module's stable code or the answer's status. */
export default function CareerProblemMessage({ problem }: { problem: CareerProblem }) {
  const { t } = useTranslation();
  return <p role="alert">{t(`career.problem.${problem}`)}</p>;
}
