import { useTranslation } from 'react-i18next';

import { useFormatMoney } from './money';
import type { TeamBudget } from './training-api';

/** One team pool for one year: allocated, spent and planned. Team totals, never per person. */
export default function BudgetTotals({ budget }: { budget: TeamBudget }) {
  const { t } = useTranslation();
  const formatMoney = useFormatMoney();
  const money = (cents: number) => formatMoney(cents, budget.currency);
  return (
    <dl className="budget-totals">
      <dt>{t('career.budget.allocated')}</dt>
      <dd>
        {budget.allocatedCents === null ? t('career.budget.notSet') : money(budget.allocatedCents)}
      </dd>
      <dt>{t('career.budget.spent')}</dt>
      <dd>{money(budget.spentCents)}</dd>
      <dt>{t('career.budget.planned')}</dt>
      <dd>{money(budget.plannedCents)}</dd>
    </dl>
  );
}
