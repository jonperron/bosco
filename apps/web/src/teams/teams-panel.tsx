import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { Problem } from '../people/people-api';
import { initialsOf } from '../initials';
import ProblemMessage from '../people/problem-message';
import TeamDetail from './team-detail';
import TeamNameForm from './team-name-form';
import { createTeam, loadTeams } from './teams-api';
import type { TeamList } from './teams-api';

interface TeamsPanelProps {
  /** The career module runs: each team shows its training budget. */
  careerEnabled?: boolean;
}

/** "Teams": the teams the signed-in manager owns, one open at a time. */
export default function TeamsPanel({ careerEnabled = false }: TeamsPanelProps) {
  const { t } = useTranslation();
  const [list, setList] = useState<TeamList | null>(null);
  const [notice, setNotice] = useState('');
  const [openId, setOpenId] = useState<string | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);

  // Only the latest load may set the list: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadTeams();
    if (load === latestLoad.current) setList(loaded);
  }, []);

  useEffect(() => {
    void reload();
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  const create = async (name: string): Promise<Problem | null> => {
    setNotice('');
    const problem = await createTeam(name);
    if (problem === null) {
      setNotice(t('teams.create.done', { name }));
      await reload();
    }
    return problem;
  };

  // The open team is not mine: close it, keep keyboard focus in the panel, drop it from the list.
  const gone = useCallback(async () => {
    setOpenId(null);
    setNotice(t('teams.problem.notFound'));
    heading.current?.focus();
    await reload();
  }, [reload, t]);

  const renamed = useCallback(async () => {
    setNotice('');
    await reload();
  }, [reload]);

  const teams = list?.kind === 'loaded' ? list.teams : [];
  const openTeam = teams.find((team) => team.id === openId);

  return (
    <section id="teams">
      <header className="card-head">
        <h2 ref={heading} tabIndex={-1}>
          {t('teams.title')}
        </h2>
        {list?.kind === 'loaded' && <span>{t('teams.list.count', { count: teams.length })}</span>}
      </header>
      <p className="card-intro">{t('teams.scope')}</p>
      <p role="status">{list === null ? t('teams.list.loading') : notice}</p>
      {list?.kind === 'failed' && (
        <>
          <ProblemMessage scope="teams" action="list" problem={list.problem} />
          <button
            type="button"
            onClick={() => {
              setList(null);
              heading.current?.focus(); // the button is about to unmount
              void reload();
            }}
          >
            {t('teams.list.retry')}
          </button>
        </>
      )}
      {list?.kind === 'loaded' && (
        <div className="teams-layout">
          <div>
            {teams.length === 0 ? (
              <p className="list-empty">{t('teams.list.empty')}</p>
            ) : (
              <ul className="teams-list" aria-label={t('teams.title')}>
                {teams.map((team) => (
                  <li key={team.id}>
                    <button
                      type="button"
                      aria-pressed={team.id === openId}
                      onClick={() => setOpenId(team.id === openId ? null : team.id)}
                    >
                      <span className="row-avatar" aria-hidden="true">
                        {initialsOf(team.name)}
                      </span>
                      <span className="row-name">{team.name}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
            <h3>{t('teams.create.title')}</h3>
            <TeamNameForm
              action="create"
              label={t('teams.create.title')}
              initial=""
              onSubmit={create}
            />
          </div>
          {openTeam !== undefined && (
            <TeamDetail
              key={openTeam.id}
              teamId={openTeam.id}
              onRenamed={renamed}
              onGone={gone}
              careerEnabled={careerEnabled}
            />
          )}
        </div>
      )}
    </section>
  );
}
