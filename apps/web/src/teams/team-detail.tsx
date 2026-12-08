import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import TeamBudget from '../career/team-budget';
import type { Person, Problem } from '../people/people-api';
import { initialsOf } from '../initials';
import ProblemMessage from '../people/problem-message';
import AddMemberForm from './add-member-form';
import TeamNameForm from './team-name-form';
import { addMember, loadTeamView, removeMember, renameTeam } from './teams-api';
import type { TeamView } from './teams-api';

interface TeamDetailProps {
  teamId: string;
  /** The name changed: the panel reloads its list. */
  onRenamed: () => Promise<void>;
  /** The team is not mine (any more): the panel closes it and reloads its list. */
  onGone: () => Promise<void>;
  /** The career module runs: the team's training budget is shown. */
  careerEnabled?: boolean;
}

/** One team I own: its name, its members, and the people I manage to add to it. */
export default function TeamDetail({
  teamId,
  onRenamed,
  onGone,
  careerEnabled = false,
}: TeamDetailProps) {
  const { t } = useTranslation();
  const [view, setView] = useState<TeamView | null>(null);
  const [notice, setNotice] = useState('');
  // While a remove is in flight every remove button waits: two would race on one reload.
  const [pending, setPending] = useState(false);
  const [removeProblem, setRemoveProblem] = useState<Problem | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [renameSending, setRenameSending] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const headingId = useId();
  const membersHeading = useId();

  // Only the latest load may set the view: an older answer arriving late is dropped.
  const latestLoad = useRef(0);
  const reload = useCallback(async () => {
    const load = ++latestLoad.current;
    const loaded = await loadTeamView(teamId);
    if (load === latestLoad.current) setView(loaded);
  }, [teamId]);

  useEffect(() => {
    void reload();
    // A late answer after unmount is dropped too.
    return () => {
      latestLoad.current += 1;
    };
  }, [reload]);

  useEffect(() => {
    if (view?.kind === 'failed' && view.problem === 'notFound') void onGone();
  }, [view, onGone]);

  // The team opens on a button press, after the create form: move focus to it, once.
  const loaded = view?.kind === 'loaded';
  useEffect(() => {
    if (loaded) heading.current?.focus();
  }, [loaded]);

  // Each action replaces the last notice and alert: a stale one must not outlive the next action.
  const attempt = () => {
    setNotice('');
    setRemoveProblem(null);
  };

  const rename = async (name: string): Promise<Problem | null> => {
    attempt();
    setRenameSending(true);
    let problem: Problem | null;
    try {
      problem = await renameTeam(teamId, name);
    } finally {
      setRenameSending(false);
    }
    if (problem === 'notFound') await onGone();
    if (problem === null) {
      setRenaming(false);
      setNotice(t('teams.rename.done', { name }));
      await Promise.all([reload(), onRenamed()]);
      heading.current?.focus(); // the form has closed, its button gone
    }
    return problem;
  };

  const add = async (person: Person): Promise<Problem | null> => {
    attempt();
    const problem = await addMember(teamId, person.id);
    if (problem === null) {
      setNotice(t('teams.add.done', { name: person.displayName }));
      heading.current?.focus(); // the last candidate added takes the form, and its button, away
    }
    // A 404 or a 409 means the view is stale (handed over, added elsewhere): reload it.
    if (problem === null || problem === 'notFound' || problem === 'conflict') await reload();
    return problem;
  };

  const remove = async (personId: string, name: string) => {
    attempt();
    setPending(true);
    const problem = await removeMember(teamId, personId);
    setPending(false);
    setRemoveProblem(problem);
    // The button was disabled while pending, and on success its row is gone.
    heading.current?.focus();
    if (problem === null) setNotice(t('teams.remove.done', { name }));
    if (problem === null || problem === 'notFound') await reload();
  };

  if (view === null || view.kind === 'failed') {
    return (
      <div className="team-detail">
        <p role="status">{view === null ? t('teams.detail.loading') : ''}</p>
        {view?.kind === 'failed' && view.problem !== 'notFound' && (
          <>
            <ProblemMessage scope="teams" action="list" problem={view.problem} />
            <button
              type="button"
              onClick={() => {
                setView(null);
                void reload();
              }}
            >
              {t('teams.list.retry')}
            </button>
          </>
        )}
      </div>
    );
  }

  const { team, people } = view;
  const memberIds = new Set(team.members.map((member) => member.personId));
  const candidates = people.filter((person) => !memberIds.has(person.id));

  return (
    <div className="team-detail" role="region" aria-labelledby={headingId}>
      <header className="team-head">
        <h3 id={headingId} ref={heading} tabIndex={-1}>
          {team.name}
        </h3>
        <span>{t('teams.members.count', { count: team.members.length })}</span>
        <span className="row-actions">
          <button
            type="button"
            aria-expanded={renaming}
            disabled={renameSending}
            aria-label={t('teams.rename.label', { name: team.name })}
            onClick={() => setRenaming(!renaming)}
          >
            {t('teams.rename.submit')}
          </button>
        </span>
      </header>
      <p role="status">{notice}</p>
      {renaming && (
        <TeamNameForm
          key={team.name}
          action="rename"
          label={t('teams.rename.label', { name: team.name })}
          initial={team.name}
          onSubmit={rename}
        />
      )}
      <h4 id={membersHeading}>{t('teams.members.title')}</h4>
      {team.members.length === 0 ? (
        <p className="list-empty">{t('teams.members.empty')}</p>
      ) : (
        <ul className="team-members" aria-labelledby={membersHeading}>
          {team.members.map((member) => (
            <li key={member.personId}>
              <span className="row-avatar" aria-hidden="true">
                {initialsOf(member.displayName)}
              </span>
              <span className="row-who">
                <span className="row-name">{member.displayName}</span>
              </span>
              <span className="row-actions">
                <button
                  type="button"
                  disabled={pending}
                  aria-label={t('teams.remove.label', { name: member.displayName })}
                  onClick={() => void remove(member.personId, member.displayName)}
                >
                  {t('teams.remove.button')}
                </button>
              </span>
            </li>
          ))}
        </ul>
      )}
      {removeProblem !== null && (
        <ProblemMessage scope="teams" action="remove" problem={removeProblem} />
      )}
      <h4>{t('teams.add.title')}</h4>
      {candidates.length === 0 ? (
        <p className="list-empty">{t('teams.add.none')}</p>
      ) : (
        <AddMemberForm candidates={candidates} onSubmit={add} />
      )}
      {careerEnabled && <TeamBudget teamId={teamId} teamName={team.name} />}
    </div>
  );
}
