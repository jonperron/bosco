import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import BudgetTotals from './budget-totals';
import { centsToInput, parseCents } from './money';
import type { CareerProblem, Loaded } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import { loadTeamBudget, setTeamBudget } from './training-api';
import type { TeamBudget as Budget } from './training-api';

// The API's budget years (training-plan.dto.ts).
const YEAR_MIN = 2000;
const YEAR_MAX = 2100;

/**
 * The training pool of one of my teams, per year: its totals and the allocated amount, which only
 * the team's manager sets. The API refuses anyone else (team_not_found); the form then
 * stays hidden.
 */
export default function TeamBudget({ teamId }: { teamId: string }) {
  const { t } = useTranslation();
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

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (allocatedCents === null || Number.isNaN(allocatedCents)) return;
    setSending(true);
    setNotice('');
    const saved = await setTeamBudget(teamId, year, allocatedCents);
    setSending(false);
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
    <section aria-labelledby={headingId}>
      <h4 id={headingId}>{t('career.budget.teamTitle', { year })}</h4>
      <button type="button" disabled={year <= YEAR_MIN} onClick={() => shift(-1)}>
        {t('career.budget.previousYear')}
      </button>{' '}
      <button type="button" disabled={year >= YEAR_MAX} onClick={() => shift(1)}>
        {t('career.budget.nextYear')}
      </button>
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
        </>
      )}
    </section>
  );
}
