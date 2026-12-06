import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import { centsToInput, parseCents, useFormatMoney } from '../career/money';
import type { Problem } from '../people/people-api';
import { loadTeams } from '../teams/teams-api';
import type { TeamList } from '../teams/teams-api';
import { LINES, loadOverview, setAllocation } from './budget-api';
import type { Line, Loaded, Overview } from './budget-api';
import { expensesKind, licencesKind, positionsKind } from './row-kinds';
import RowSection, { MAX_CENTS } from './row-section';

// The API's budget years, 2000 to 2100.
const YEARS = Array.from({ length: 101 }, (_, index) => 2000 + index);

/**
 * The Budget page: for one of my teams and a year, what was allocated, planned or spent and
 * left per line; each used figure opens the rows it sums.
 */
export default function BudgetPanel({ careerEnabled }: { careerEnabled: boolean }) {
  const { t } = useTranslation();
  const headingId = useId();
  const [teams, setTeams] = useState<TeamList | null>(null);
  const [teamId, setTeamId] = useState('');
  const [year, setYear] = useState(() => new Date().getFullYear());
  const [overview, setOverview] = useState<Loaded<Overview> | null>(null);
  const [shown, setShown] = useState<Line>('headcount');

  const reloadTeams = useCallback(async () => {
    setTeams(null);
    const loaded = await loadTeams();
    setTeams(loaded);
    if (loaded.kind === 'loaded') setTeamId((chosen) => chosen || (loaded.teams[0]?.id ?? ''));
  }, []);

  useEffect(() => {
    void reloadTeams();
  }, [reloadTeams]);

  // Only the latest load may land: a late answer for another team or year is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    if (teamId === '') return;
    const current = ++latestLoad.current;
    const loaded = await loadOverview(teamId, year);
    if (current === latestLoad.current) setOverview(loaded);
  }, [teamId, year]);

  useEffect(() => {
    setOverview(null);
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  // A write that lands after the picker moved reloads the selection on screen, not its own.
  const reloadShown = useRef(reload);
  useEffect(() => {
    reloadShown.current = reload;
  }, [reload]);

  const value = overview?.kind === 'loaded' ? overview.value : null;
  const rowProps = (loaded: Overview) => ({
    teamId: loaded.teamId,
    year: loaded.year,
    currency: loaded.currency,
    suggestions: loaded.expenseCategories,
    onChange: () => void reloadShown.current(),
  });

  return (
    <section id="budget" aria-labelledby={headingId}>
      <h2 id={headingId}>{t('budget.title')}</h2>
      {teams === null && <p role="status">{t('budget.loading')}</p>}
      {teams?.kind === 'failed' && (
        <Failure problem={teams.problem} onRetry={() => void reloadTeams()} />
      )}
      {teams?.kind === 'loaded' && teams.teams.length === 0 && (
        <p>
          {t('budget.noTeam')} <a href="#teams">{t('budget.createTeam')}</a>
        </p>
      )}
      {teams?.kind === 'loaded' && teams.teams.length > 0 && (
        <div className="budget-pickers">
          <label>
            {t('budget.team')}
            <select value={teamId} onChange={(event) => setTeamId(event.target.value)}>
              {teams.teams.map((team) => (
                <option key={team.id} value={team.id}>
                  {team.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            {t('budget.year')}
            <select value={year} onChange={(event) => setYear(Number(event.target.value))}>
              {YEARS.map((each) => (
                <option key={each} value={each}>
                  {each}
                </option>
              ))}
            </select>
          </label>
        </div>
      )}
      {teamId !== '' && overview === null && <p role="status">{t('budget.loading')}</p>}
      {overview?.kind === 'failed' && (
        <Failure problem={overview.problem} onRetry={() => void reload()} />
      )}
      {value !== null && (
        <>
          <OverviewTable
            overview={value}
            careerEnabled={careerEnabled}
            shown={shown}
            onShow={setShown}
            onSaved={() => void reloadShown.current()}
          />
          {shown === 'headcount' && <RowSection kind={positionsKind} {...rowProps(value)} />}
          {shown === 'licences' && <RowSection kind={licencesKind} {...rowProps(value)} />}
          {shown === 'expenses' && <RowSection kind={expensesKind} {...rowProps(value)} />}
        </>
      )}
    </section>
  );
}

function Failure({ problem, onRetry }: { problem: Problem; onRetry: () => void }) {
  const { t } = useTranslation();
  return (
    <>
      <p role="alert">{t(`budget.problem.${problem}`)}</p>
      <button type="button" onClick={onRetry}>
        {t('budget.retry')}
      </button>
    </>
  );
}

interface OverviewTableProps {
  overview: Overview;
  careerEnabled: boolean;
  shown: Line;
  onShow: (line: Line) => void;
  onSaved: () => void;
}

function OverviewTable({ overview, careerEnabled, shown, onShow, onSaved }: OverviewTableProps) {
  const { t } = useTranslation();
  const formatMoney = useFormatMoney();
  const money = (cents: number) => formatMoney(cents, overview.currency);
  const [notice, setNotice] = useState('');

  return (
    <>
      <table
        className="budget-overview"
        aria-label={t('budget.overview', { year: overview.year, team: overview.teamName })}
      >
        <thead>
          <tr>
            <th scope="col">{t('budget.column.line')}</th>
            <th scope="col">{t('budget.column.allocated')}</th>
            <th scope="col">{t('budget.column.used')}</th>
            <th scope="col">{t('budget.column.left')}</th>
          </tr>
        </thead>
        <tbody>
          {LINES.map((line) => {
            const amounts = overview.lines.find((each) => each.line === line);
            if (amounts === undefined) return null;
            const label = t(`budget.line.${line}`);
            return (
              <tr key={line}>
                <th scope="row">
                  {label}
                  {line === 'headcount' && (
                    <span className="budget-detail">
                      {t('budget.headcount', {
                        members: t('budget.members', { count: overview.members }),
                        positions: t('budget.openPositions', { count: overview.openPositions }),
                      })}
                    </span>
                  )}
                </th>
                <td>
                  <AllocationForm
                    key={`${overview.teamId}-${overview.year}-${amounts.allocatedCents}`}
                    overview={overview}
                    line={line}
                    allocatedCents={amounts.allocatedCents}
                    onSaving={() => setNotice('')}
                    onSaved={() => {
                      setNotice(t('budget.allocation.saved'));
                      onSaved();
                    }}
                  />
                </td>
                <td>
                  <button
                    type="button"
                    aria-pressed={shown === line}
                    aria-label={t('budget.showRows', {
                      amount: money(amounts.usedCents),
                      line: label,
                    })}
                    onClick={() => onShow(line)}
                  >
                    {money(amounts.usedCents)}
                  </button>
                </td>
                <td>{money(amounts.leftCents)}</td>
              </tr>
            );
          })}
          <tr>
            <th scope="row">{t('budget.line.total')}</th>
            <td>{money(overview.total.allocatedCents)}</td>
            <td>{money(overview.total.usedCents)}</td>
            <td>{money(overview.total.leftCents)}</td>
          </tr>
          <tr>
            <th scope="row">{t('budget.line.training')}</th>
            <td colSpan={3}>
              {careerEnabled ? (
                <a href="#teams">{t('budget.training.link')}</a>
              ) : (
                t('budget.training.off')
              )}
            </td>
          </tr>
        </tbody>
      </table>
      <p role="status">{notice}</p>
    </>
  );
}

interface AllocationFormProps {
  overview: Overview;
  line: Line;
  allocatedCents: number;
  onSaving: () => void;
  onSaved: () => void;
}

function AllocationForm({
  overview,
  line,
  allocatedCents,
  onSaving,
  onSaved,
}: AllocationFormProps) {
  const { t } = useTranslation();
  const [text, setText] = useState(centsToInput(allocatedCents));
  const [problem, setProblem] = useState<Problem | 'badAmount' | null>(null);
  const [sending, setSending] = useState(false);
  const label = t(`budget.line.${line}`);

  async function save(event: FormEvent) {
    event.preventDefault();
    onSaving();
    const cents = parseCents(text, MAX_CENTS);
    if (cents === null || Number.isNaN(cents)) {
      setProblem('badAmount');
      return;
    }
    setSending(true);
    const failed = await setAllocation(overview.teamId, overview.year, line, cents);
    setSending(false);
    setProblem(failed);
    if (failed === null) onSaved();
  }

  return (
    <form className="budget-allocation" onSubmit={(event) => void save(event)}>
      <input
        aria-label={t('budget.allocation.field', { line: label, currency: overview.currency })}
        inputMode="decimal"
        required
        value={text}
        aria-invalid={problem === 'badAmount'}
        onChange={(event) => setText(event.target.value)}
      />
      <button
        type="submit"
        disabled={sending}
        aria-label={t('budget.allocation.save', { line: label })}
      >
        {t('budget.save')}
      </button>
      {problem !== null && (
        <p role="alert">
          {problem === 'badAmount' ? t('budget.badAmount') : t(`budget.problem.${problem}`)}
        </p>
      )}
    </form>
  );
}
