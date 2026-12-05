import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useFormatDay } from '../career/use-format-date';
import { addDays, localDay } from '../tasks/dates';
import { loadTeams } from '../teams/teams-api';
import { loadRenewals } from './budget-api';
import type { Licence } from './budget-api';

/** How far ahead a renewal needs the manager's attention. */
const WINDOW_DAYS = 30;

interface Renewal {
  licence: Licence;
  teamName: string;
}

type Load = { kind: 'loaded'; renewals: Renewal[] } | { kind: 'failed' };

/** The home page card of the budget module: the licences renewing in the next 30 days. */
export default function RenewalsCard() {
  const { t } = useTranslation();
  const formatDay = useFormatDay();
  const headingId = useId();
  const [load, setLoad] = useState<Load | null>(null);

  // Only the latest load may land: a late answer of an older one is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const current = ++latestLoad.current;
    setLoad(null);
    const today = localDay(new Date());
    const [licences, teams] = await Promise.all([
      loadRenewals(today, addDays(today, WINDOW_DAYS)),
      loadTeams(),
    ]);
    if (current !== latestLoad.current) return;
    if (licences.kind === 'failed' || teams.kind === 'failed') {
      setLoad({ kind: 'failed' });
      return;
    }
    const names = new Map(teams.teams.map((team) => [team.id, team.name]));
    setLoad({
      kind: 'loaded',
      renewals: licences.value.map((licence) => ({
        licence,
        teamName: names.get(licence.teamId) ?? '',
      })),
    });
  }, []);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  return (
    <section aria-labelledby={headingId}>
      <header className="card-head">
        <h2 id={headingId}>{t('budget.renewals.title')}</h2>
        <a href="#budget">{t('budget.renewals.all')}</a>
      </header>
      {load === null && <p role="status">{t('budget.loading')}</p>}
      {load?.kind === 'failed' && (
        <>
          <p role="alert">{t('budget.renewals.failed')}</p>
          <button type="button" onClick={() => void reload()}>
            {t('budget.retry')}
          </button>
        </>
      )}
      {load?.kind === 'loaded' && load.renewals.length === 0 && (
        <p>{t('budget.renewals.none', { days: WINDOW_DAYS })}</p>
      )}
      {load?.kind === 'loaded' && load.renewals.length > 0 && (
        <ul className="today-attention">
          {load.renewals.map(({ licence, teamName }) => (
            <li key={licence.id} className="today-warning">
              <a href="#budget">
                {t('budget.renewals.item', {
                  name: licence.name,
                  team: teamName,
                  date: licence.renewsOn ? formatDay(licence.renewsOn) : '',
                })}
              </a>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
