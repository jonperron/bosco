import { useTranslation } from 'react-i18next';

import { useFormatMoney } from './money';
import type { TeamBudget } from './training-api';

/** One team pool for one year: allocated, spent and planned. Team totals, never per person. */
export default function BudgetTotals({ budget }: { budget: TeamBudget }) {
  const { t } = useTranslation();
  const formatMoney = useFormatMoney();
  const money = (cents: number) => formatMoney(cents, budget.currency);
  // One tile per figure: a div may group a dt with its dd.
  return (
    <dl className="budget-totals">
      <div>
        <dt>{t('career.budget.allocated')}</dt>
        {budget.allocatedCents === null ? (
          <dd className="budget-unset">{t('career.budget.notSet')}</dd>
        ) : (
          <dd>{money(budget.allocatedCents)}</dd>
        )}
      </div>
      <div>
        <dt>{t('career.budget.spent')}</dt>
        <dd>{money(budget.spentCents)}</dd>
      </div>
      <div>
        <dt>{t('career.budget.planned')}</dt>
        <dd>{money(budget.plannedCents)}</dd>
      </div>
    </dl>
  );
}
