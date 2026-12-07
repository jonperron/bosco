import { useCallback, useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

import type { Loaded } from '../people/people-api';
import { loadDeployments, loadIncidents } from './dora-api';
import type { Deployments, Incident, Incidents, Period } from './dora-api';
import Failure from './failure';
import { formatDuration, formatMoment, safeUrl } from './format';

/** An external record: a link to the CI run or tracker when its url is https, else plain text. */
function External({ url, children }: { url: string | null | undefined; children: ReactNode }) {
  const href = safeUrl(url);
  if (href === null) return <>{children}</>;
  return (
    <a href={href} target="_blank" rel="noopener noreferrer">
      {children}
    </a>
  );
}

/** Loads one list of rows for the period; a new period or kind is a new mount. */
function useRows<T>(load: (period: Period) => Promise<Loaded<T>>, period: Period) {
  const [rows, setRows] = useState<Loaded<T> | null>(null);
  const reload = useCallback(async () => {
    setRows(null);
    setRows(await load(period));
  }, [load, period]);
  useEffect(() => {
    void reload();
  }, [reload]);
  return { rows, reload };
}

/** The deployments a figure is computed from, newest first, with their commits. */
export function DeploymentRows({ period }: { period: Period }) {
  const { t, i18n } = useTranslation();
  const { rows, reload } = useRows<Deployments>(loadDeployments, period);
  if (rows === null) return <p role="status">{t('dora.rows.loading')}</p>;
  if (rows.kind === 'failed') return <Failure problem={rows.problem} onRetry={reload} />;
  const { deployments, truncated } = rows.value;
  if (deployments.length === 0) return <p>{t('dora.rows.noDeployments')}</p>;
  return (
    <>
      {truncated && <p>{t('dora.rows.truncated')}</p>}
      <table className="dora-rows" aria-label={t('dora.rows.deployments')}>
        <thead>
          <tr>
            <th scope="col">{t('dora.column.deployedAt')}</th>
            <th scope="col">{t('dora.column.service')}</th>
            <th scope="col">{t('dora.column.outcome')}</th>
            <th scope="col">{t('dora.column.rework')}</th>
            <th scope="col">{t('dora.column.changes')}</th>
            <th scope="col">{t('dora.column.run')}</th>
          </tr>
        </thead>
        <tbody>
          {deployments.map((deployment) => (
            <tr key={deployment.id}>
              <td>{formatMoment(deployment.deployedAt, i18n.language)}</td>
              <td>{deployment.service}</td>
              <td>
                {t(`dora.outcome.${deployment.outcome === 'failure' ? 'failure' : 'success'}`)}
              </td>
              <td>{deployment.rework ? t('dora.yes') : t('dora.no')}</td>
              <td>
                {deployment.changes.map((change) => (
                  <code key={change.sha} title={change.sha} className="dora-sha">
                    {change.sha.slice(0, 7)}
                  </code>
                ))}
                {deployment.changeCount > deployment.changes.length && (
                  <span>
                    {t('dora.rows.moreChanges', {
                      count: deployment.changeCount - deployment.changes.length,
                    })}
                  </span>
                )}
              </td>
              <td>
                <External url={deployment.url}>{deployment.externalId}</External>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}

/** A list of incidents with how long each took to resolve; still open ones say so. */
function IncidentTable({ incidents, label }: { incidents: readonly Incident[]; label: string }) {
  const { t, i18n } = useTranslation();
  return (
    <table className="dora-rows" aria-label={label}>
      <thead>
        <tr>
          <th scope="col">{t('dora.column.startedAt')}</th>
          <th scope="col">{t('dora.column.service')}</th>
          <th scope="col">{t('dora.column.resolvedAt')}</th>
          <th scope="col">{t('dora.column.restoredIn')}</th>
          <th scope="col">{t('dora.column.incident')}</th>
        </tr>
      </thead>
      <tbody>
        {incidents.map((incident) => {
          const resolvedAt = incident.resolvedAt ?? null;
          return (
            <tr key={incident.id}>
              <td>{formatMoment(incident.startedAt, i18n.language)}</td>
              <td>{incident.service}</td>
              <td>
                {resolvedAt === null
                  ? t('dora.rows.open')
                  : formatMoment(resolvedAt, i18n.language)}
              </td>
              <td>
                {resolvedAt === null
                  ? '-'
                  : formatDuration(
                      (Date.parse(resolvedAt) - Date.parse(incident.startedAt)) / 1000,
                      i18n.language,
                    )}
              </td>
              <td>
                <External url={incident.url}>{incident.externalId}</External>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

/**
 * The incidents time to restore is computed from (resolved in the period), then, separately,
 * those still open at its end, which the figure does not count.
 */
export function IncidentRows({ period }: { period: Period }) {
  const { t } = useTranslation();
  const { rows, reload } = useRows<Incidents>(loadIncidents, period);
  if (rows === null) return <p role="status">{t('dora.rows.loading')}</p>;
  if (rows.kind === 'failed') return <Failure problem={rows.problem} onRetry={reload} />;
  const { resolved, resolvedTruncated, open, openTruncated } = rows.value;
  return (
    <>
      <h3>{t('dora.rows.incidents')}</h3>
      {resolvedTruncated && <p>{t('dora.rows.truncated')}</p>}
      {resolved.length === 0 ? (
        <p>{t('dora.rows.noIncidents')}</p>
      ) : (
        <IncidentTable incidents={resolved} label={t('dora.rows.incidents')} />
      )}
      <h3>{t('dora.rows.openIncidents')}</h3>
      {openTruncated && <p>{t('dora.rows.truncated')}</p>}
      {open.length === 0 ? (
        <p>{t('dora.rows.noOpenIncidents')}</p>
      ) : (
        <IncidentTable incidents={open} label={t('dora.rows.openIncidents')} />
      )}
    </>
  );
}
