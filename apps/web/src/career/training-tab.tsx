import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import BudgetTotals from './budget-totals';
import type { CareerProblem, Loaded } from './one-on-ones-api';
import PlanBuilder from './plan-builder';
import CareerProblemMessage from './problem-message';
import SkillsSection from './skills-section';
import { loadTrainingView } from './training-api';
import type { TrainingView } from './training-api';
import TrainingItems from './training-items';

interface TrainingTabProps {
  personId: string;
  name: string;
}

/** A person's training plan: skills to grow, this year's team pools, and the planned learning. */
export default function TrainingTab({ personId, name }: TrainingTabProps) {
  const { t } = useTranslation();
  const [view, setView] = useState<Loaded<TrainingView> | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const headingId = useId();
  const budgetHeading = useId();
  const [building, setBuilding] = useState(false);

  // Only the latest load may set the view: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadTrainingView(personId);
    if (load === latestLoad.current) setView(loaded);
  }, [personId]);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  return (
    <div className="training-plan" role="region" aria-labelledby={headingId}>
      <h3 id={headingId} ref={heading} tabIndex={-1}>
        {t('career.training.title', { name })}
      </h3>
      <button
        type="button"
        aria-expanded={building}
        aria-label={t('career.training.buildPlanOpen', { name })}
        onClick={() => setBuilding(!building)}
      >
        {t('career.training.buildPlan')}
      </button>
      {building && (
        <PlanBuilder personId={personId} name={name} focusOnOpen onSaved={() => void reload()} />
      )}
      <p role="status">{view === null ? t('career.training.loading') : ''}</p>
      {view?.kind === 'failed' && (
        <>
          <CareerProblemMessage problem={view.problem} />
          <button
            type="button"
            onClick={() => {
              setView(null);
              heading.current?.focus(); // the button is about to unmount
              void reload();
            }}
          >
            {t('career.retry')}
          </button>
        </>
      )}
      {view?.kind === 'loaded' && (
        <>
          <SkillsSection personId={personId} name={name} view={view.value} onChanged={reload} />
          <section aria-labelledby={budgetHeading}>
            <h4 id={budgetHeading}>{t('career.budget.title', { year: view.value.year })}</h4>
            <PersonBudgets view={view.value} />
          </section>
          <TrainingItems personId={personId} view={view.value} onChanged={reload} />
        </>
      )}
    </div>
  );
}

/** The pools this year's items of the person are charged to: read only, edited on the team. */
function PersonBudgets({ view }: { view: TrainingView }) {
  const { t } = useTranslation();
  const charged = [
    ...new Set(
      view.items.flatMap((item) =>
        item.year === view.year && item.budgetTeamId !== null ? [item.budgetTeamId] : [],
      ),
    ),
  ];
  if (charged.length === 0) return <p>{t('career.budget.noneCharged', { year: view.year })}</p>;
  return (
    <ul>
      {charged.map((teamId) => {
        const budget = view.budgets[teamId];
        const team = view.teams.find((mine) => mine.id === teamId);
        return (
          <li key={teamId}>
            {team?.name ?? t('career.budget.otherTeam')}
            {budget?.kind === 'loaded' && <BudgetTotals budget={budget.value} />}
            {budget?.kind === 'failed' && <BudgetProblem problem={budget.problem} />}
          </li>
        );
      })}
    </ul>
  );
}

/** Another manager's pool is not readable: say so plainly rather than as an error. */
function BudgetProblem({ problem }: { problem: CareerProblem }) {
  const { t } = useTranslation();
  if (problem === 'team_not_found') return <p>{t('career.budget.notYours')}</p>;
  return <CareerProblemMessage problem={problem} />;
}
