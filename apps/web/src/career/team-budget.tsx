import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import AlertIcon from './alert-icon';
import BudgetTotals from './budget-totals';
import { centsToInput, parseCents, useFormatMoney } from './money';
import type { CareerProblem, Loaded } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import { loadTeamBudget, setTeamBudget } from './training-api';
import type { TeamBudget as Budget } from './training-api';

// The API's budget years (training-plan.dto.ts).
const YEAR_MIN = 2000;
const YEAR_MAX = 2100;

/** A left or right arrow for the year buttons, decorative: the button carries the label. */
function Chevron({ path }: { path: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={18}
      height={18}
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d={path} />
    </svg>
  );
}

/** By how much spent and planned costs pass the allocation; 0 when they fit or none is set. */
function overrunCents(budget: Budget): number {
  if (budget.allocatedCents === null) return 0;
  return Math.max(0, budget.spentCents + budget.plannedCents - budget.allocatedCents);
}

/**
 * The training pool of one of my teams, per year: its totals and the allocated amount, which only
 * the team's manager sets. The API refuses anyone else (team_not_found); the form then
 * stays hidden.
 */
export default function TeamBudget({ teamId, teamName }: { teamId: string; teamName: string }) {
  const { t } = useTranslation();
  const formatMoney = useFormatMoney();
  const [year, setYear] = useState(new Date().getFullYear());
  const [budget, setBudget] = useState<Loaded<Budget> | null>(null);
  const [allocated, setAllocated] = useState('');
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [notice, setNotice] = useState('');
  const [sending, setSending] = useState(false);
  const headingId = useId();

  // Only the latest load may set the budget: an older year arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadTeamBudget(teamId, year);
    if (load !== latestLoad.current) return;
    setBudget(loaded);
    if (loaded.kind === 'loaded') setAllocated(centsToInput(loaded.value.allocatedCents));
  }, [teamId, year]);

  useEffect(() => {
    setBudget(null);
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  const allocatedCents = parseCents(allocated);
  const overrun = budget?.kind === 'loaded' ? overrunCents(budget.value) : 0;

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (allocatedCents === null || Number.isNaN(allocatedCents)) return;
    setSending(true);
    setNotice('');
    const load = latestLoad.current;
    const saved = await setTeamBudget(teamId, year, allocatedCents);
    setSending(false);
    // The year changed while saving: the new year's load owns the card now.
    if (load !== latestLoad.current) return;
    setProblem(saved.kind === 'failed' ? saved.problem : null);
    if (saved.kind === 'loaded') {
      latestLoad.current += 1; // a load still in flight would undo the save
      setBudget(saved);
      setNotice(t('career.budget.saved'));
    }
  };

  const shift = (by: number) => {
    setProblem(null);
    setNotice('');
    setYear(year + by);
  };

  return (
    <section className="team-budget" aria-labelledby={headingId}>
      <header className="budget-head">
        <h4 id={headingId}>{t('career.budget.teamTitle', { year })}</h4>
        <span className="budget-years">
          <button
            type="button"
            aria-label={t('career.budget.previousYear')}
            disabled={year <= YEAR_MIN}
            onClick={() => shift(-1)}
          >
            <Chevron path="M15 18l-6-6 6-6" />
          </button>
          <button
            type="button"
            aria-label={t('career.budget.nextYear')}
            disabled={year >= YEAR_MAX}
            onClick={() => shift(1)}
          >
            <Chevron path="M9 18l6-6-6-6" />
          </button>
        </span>
        <span className="budget-pool">{t('career.budget.teamPool', { name: teamName })}</span>
      </header>
      <p role="status">{budget === null ? t('career.budget.loading') : notice}</p>
      {budget?.kind === 'failed' && (
        <>
          <CareerProblemMessage problem={budget.problem} />
          {budget.problem !== 'team_not_found' && (
            <button type="button" onClick={() => void reload()}>
              {t('career.retry')}
            </button>
          )}
        </>
      )}
      {budget?.kind === 'loaded' && (
        <>
          <BudgetTotals budget={budget.value} />
          {overrun > 0 && (
            <p className="budget-warning">
              <AlertIcon />
              <strong>
                {t('career.budget.overrun', {
                  amount: formatMoney(overrun, budget.value.currency),
                })}
              </strong>
            </p>
          )}
          <form
            aria-label={t('career.budget.form', { year })}
            onSubmit={(event) => void save(event)}
          >
            <label>
              {t('career.budget.allocatedField', { currency: budget.value.currency })}
              <input
                required
                inputMode="decimal"
                value={allocated}
                aria-invalid={Number.isNaN(allocatedCents)}
                onChange={(event) => setAllocated(event.target.value)}
              />
            </label>
            {Number.isNaN(allocatedCents) && <p role="alert">{t('career.training.badCost')}</p>}
            {problem !== null && <CareerProblemMessage problem={problem} />}
            <button type="submit" disabled={sending}>
              {t('career.budget.submit')}
            </button>
          </form>
          <p className="budget-source">{t('career.budget.source')}</p>
        </>
      )}
    </section>
  );
}
