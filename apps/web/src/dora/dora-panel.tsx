import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { Loaded } from '../people/people-api';
import { loadTeams } from '../teams/teams-api';
import type { TeamList } from '../teams/teams-api';
import { METRICS, loadOverview } from './dora-api';
import type { Metric, Overview } from './dora-api';
import Failure from './failure';
import { formatDuration, formatRate, utcDay } from './format';
import { DeploymentRows, IncidentRows } from './metric-rows';
import TokensPanel from './tokens-panel';

/** What each figure's row count counts. */
const ROWS_OF: Readonly<Record<Metric, 'deployments' | 'changes' | 'incidents'>> = {
  deploymentFrequency: 'deployments',
  leadTime: 'changes',
  changeFailureRate: 'deployments',
  reworkRate: 'deployments',
  timeToRestore: 'incidents',
};

/**
 * The DORA page: for one of my teams and a period (the last 28 days by default), the five
 * delivery figures; each opens the deployments or incidents it is computed from.
 */
export default function DoraPanel() {
  const { t } = useTranslation();
  const headingId = useId();
  const [teams, setTeams] = useState<TeamList | null>(null);
  const [teamId, setTeamId] = useState('');
  const [from, setFrom] = useState(() => utcDay(new Date(), 27));
  const [to, setTo] = useState(() => utcDay(new Date()));
  const [overview, setOverview] = useState<Loaded<Overview> | null>(null);
  const [shown, setShown] = useState<Metric | null>(null);

  const reloadTeams = useCallback(async () => {
    setTeams(null);
    const loaded = await loadTeams();
    setTeams(loaded);
    // A chosen team that is gone (deleted elsewhere) falls back to the first one.
    if (loaded.kind === 'loaded') {
      setTeamId((chosen) =>
        loaded.teams.some((team) => team.id === chosen) ? chosen : (loaded.teams[0]?.id ?? ''),
      );
    }
  }, []);

  useEffect(() => {
    void reloadTeams();
  }, [reloadTeams]);

  const period = useMemo(() => ({ team: teamId, from, to }), [teamId, from, to]);

  // Only the latest load may land: a late answer for another team or period is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    // An emptied date field waits for a full date rather than asking for the default period.
    if (period.team === '' || period.from === '' || period.to === '') return;
    const current = ++latestLoad.current;
    const loaded = await loadOverview(period);
    if (current === latestLoad.current) setOverview(loaded);
  }, [period]);

  useEffect(() => {
    setOverview(null);
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  const teamName =
    teams?.kind === 'loaded' ? (teams.teams.find((team) => team.id === teamId)?.name ?? '') : '';
  const value = overview?.kind === 'loaded' ? overview.value : null;

  return (
    <section id="dora" aria-labelledby={headingId}>
      <h2 id={headingId}>{t('dora.title')}</h2>
      {teams === null && <p role="status">{t('dora.loading')}</p>}
      {teams?.kind === 'failed' && (
        <Failure problem={teams.problem} onRetry={() => void reloadTeams()} />
      )}
      {teams?.kind === 'loaded' && teams.teams.length === 0 && (
        <p>
          {t('dora.noTeam')} <a href="#teams">{t('dora.createTeam')}</a>
        </p>
      )}
      {teams?.kind === 'loaded' && teams.teams.length > 0 && (
        <div className="dora-pickers">
          <label>
            {t('dora.team')}
            <select value={teamId} onChange={(event) => setTeamId(event.target.value)}>
              {teams.teams.map((team) => (
                <option key={team.id} value={team.id}>
                  {team.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            {t('dora.from')}
            <input
              type="date"
              required
              value={from}
              max={to}
              onChange={(event) => setFrom(event.target.value)}
            />
          </label>
          <label>
            {t('dora.to')}
            <input
              type="date"
              required
              value={to}
              min={from}
              onChange={(event) => setTo(event.target.value)}
            />
          </label>
        </div>
      )}
      {teamId !== '' && from !== '' && to !== '' && overview === null && (
        <p role="status">{t('dora.loading')}</p>
      )}
      {overview?.kind === 'failed' && (
        <Failure problem={overview.problem} onRetry={() => void reload()} />
      )}
      {value !== null && (
        <>
          <Figures overview={value} teamName={teamName} shown={shown} onShow={setShown} />
          {shown === 'timeToRestore' && (
            <IncidentRows key={`${teamId}-${from}-${to}`} period={period} />
          )}
          {shown !== null && shown !== 'timeToRestore' && (
            <DeploymentRows key={`${teamId}-${from}-${to}`} period={period} />
          )}
        </>
      )}
      {teamId !== '' && <TokensPanel teamId={teamId} />}
    </section>
  );
}

interface FiguresProps {
  overview: Overview;
  teamName: string;
  shown: Metric | null;
  onShow: (metric: Metric) => void;
}

/** The five figures, each with the count of rows it rests on; "no data" is never a zero. */
function Figures({ overview, teamName, shown, onShow }: FiguresProps) {
  const { t, i18n } = useTranslation();
  const language = i18n.language;

  const format = (metric: Metric, figure: number): string => {
    if (metric === 'deploymentFrequency') {
      const perWeek = new Intl.NumberFormat(language, { maximumFractionDigits: 1 }).format(figure);
      return t('dora.perWeek', { value: perWeek });
    }
    if (metric === 'leadTime' || metric === 'timeToRestore')
      return formatDuration(figure, language);
    return formatRate(figure, language);
  };

  return (
    <ul className="dora-figures" aria-label={t('dora.figures', { team: teamName })}>
      {METRICS.map((metric) => {
        const { value, rows } = overview[metric];
        const label = t(`dora.metric.${metric}`);
        const shownValue = value == null ? t('dora.noData') : format(metric, value);
        const rowCount = t(`dora.count.${ROWS_OF[metric]}`, { count: rows });
        return (
          <li key={metric}>
            <button
              type="button"
              aria-pressed={shown === metric}
              aria-label={t('dora.showRows', { metric: label, value: shownValue, rows: rowCount })}
              onClick={() => onShow(metric)}
            >
              <span className="dora-figure-label">{label}</span>
              <span className="dora-figure-value">{shownValue}</span>
              <span className="dora-figure-rows">{rowCount}</span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}
