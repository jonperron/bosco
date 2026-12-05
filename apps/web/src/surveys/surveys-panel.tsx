import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { loadPeople } from '../people/people-api';
import type { Person, Problem } from '../people/people-api';
import { loadTeam, loadTeams } from '../teams/teams-api';
import type { Team } from '../teams/teams-api';
import SurveyDetail from './survey-detail';
import SurveyForm from './survey-form';
import {
  closeSurvey,
  createSurvey,
  deleteSurvey,
  loadSurvey,
  loadSurveys,
  openSurvey,
  remindSurvey,
  updateSurvey,
} from './surveys-api';
import type {
  SurveyFields,
  SurveyList,
  SurveyLoad,
  SurveyProblem,
  SurveyWrite,
} from './surveys-api';

/** Which action failed: the 422 of an opening and the 429 of a reminder get their own words. */
type Action = 'save' | 'open' | 'close' | 'remind' | 'delete';

const loadTeamMembers = async (teamId: string): Promise<string[] | null> => {
  const loaded = await loadTeam(teamId);
  return loaded.kind === 'loaded' ? loaded.team.members.map((member) => member.personId) : null;
};

/** The Surveys screen: the list, a draft's form, and one survey's counts and results. */
export default function SurveysPanel() {
  const { t } = useTranslation();
  const headingId = useId();
  const [list, setList] = useState<SurveyList | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<SurveyLoad | null>(null);
  const [editing, setEditing] = useState<'new' | 'draft' | null>(null);
  const [people, setPeople] = useState<Person[]>([]);
  const [teams, setTeams] = useState<Team[]>([]);
  const [peopleProblem, setPeopleProblem] = useState<Problem | null>(null);
  // Saving filters the recipients against the people: never before they have loaded.
  const [peopleReady, setPeopleReady] = useState(false);
  const [problem, setProblem] = useState<{ action: Action; problem: SurveyProblem } | null>(null);
  const [busy, setBusy] = useState(false);

  const latestList = useRef(0);
  const reloadList = useCallback(async () => {
    const current = ++latestList.current;
    const loaded = await loadSurveys();
    if (current === latestList.current) setList(loaded);
  }, []);

  useEffect(() => {
    void reloadList();
    return () => {
      latestList.current += 1;
    };
  }, [reloadList]);

  const latestDetail = useRef(0);
  const reloadDetail = useCallback(async (id: string) => {
    const current = ++latestDetail.current;
    setDetail(null);
    const loaded = await loadSurvey(id);
    if (current === latestDetail.current) setDetail(loaded);
  }, []);

  useEffect(() => {
    if (selectedId !== null) void reloadDetail(selectedId);
    return () => {
      latestDetail.current += 1;
    };
  }, [selectedId, reloadDetail]);

  // The recipients to pick from, only while a form is open.
  const latestPeople = useRef(0);
  const reloadPeople = useCallback(async () => {
    const current = ++latestPeople.current;
    setPeopleReady(false);
    const [loadedPeople, loadedTeams] = await Promise.all([loadPeople(), loadTeams()]);
    if (current !== latestPeople.current) return;
    setPeople(loadedPeople.kind === 'loaded' ? loadedPeople.people : []);
    setPeopleReady(loadedPeople.kind === 'loaded');
    setTeams(loadedTeams.kind === 'loaded' ? loadedTeams.teams : []);
    const failed = [loadedPeople, loadedTeams].find((each) => each.kind === 'failed');
    setPeopleProblem(failed?.kind === 'failed' ? failed.problem : null);
  }, []);

  useEffect(() => {
    if (editing !== null) void reloadPeople();
    return () => {
      latestPeople.current += 1;
    };
  }, [editing, reloadPeople]);

  // The survey on screen now: an action that lands after another pick leaves that pick alone.
  const selection = useRef(selectedId);
  useEffect(() => {
    selection.current = selectedId;
  }, [selectedId]);

  async function run(action: Action, call: () => Promise<SurveyWrite>): Promise<SurveyWrite> {
    setBusy(true);
    const outcome = await call();
    setBusy(false);
    setProblem(outcome.kind === 'failed' ? { action, problem: outcome.problem } : null);
    void reloadList();
    return outcome;
  }

  async function save(fields: SurveyFields) {
    const id = editing === 'draft' ? selectedId : null;
    const started = selectedId;
    const outcome = await run('save', () =>
      id === null ? createSurvey(fields) : updateSurvey(id, fields),
    );
    if (outcome.kind !== 'saved' || selection.current !== started) return;
    setEditing(null);
    const savedId = outcome.survey?.id ?? id;
    if (savedId === selectedId && savedId !== null) void reloadDetail(savedId);
    else setSelectedId(savedId);
  }

  async function act(action: Action, call: (id: string) => Promise<SurveyWrite>) {
    if (selectedId === null) return;
    const id = selectedId;
    const outcome = await run(action, () => call(id));
    if (selection.current !== id) return;
    if (action === 'delete' && outcome.kind === 'saved') setSelectedId(null);
    else void reloadDetail(id);
  }

  function select(id: string) {
    setEditing(null);
    setProblem(null);
    if (id === selectedId) void reloadDetail(id);
    else setSelectedId(id);
  }

  const problemText = (failure: { action: Action; problem: SurveyProblem }) =>
    t(`surveys.problem.${failure.action}.${failure.problem}`, {
      defaultValue: t(`surveys.problem.${failure.problem}`),
    });
  const survey =
    detail?.kind === 'loaded' && detail.survey.id === selectedId ? detail.survey : null;

  return (
    <section id="surveys" aria-labelledby={headingId}>
      <div className="card-head">
        <h2 id={headingId}>{t('surveys.title')}</h2>
        <button
          type="button"
          onClick={() => {
            setProblem(null);
            setEditing('new');
          }}
        >
          {t('surveys.new')}
        </button>
      </div>
      <p className="today-source">{t('surveys.anonymity')}</p>
      {problem !== null && <p role="alert">{problemText(problem)}</p>}

      {list === null && <p role="status">{t('surveys.loading')}</p>}
      {list?.kind === 'failed' && (
        <>
          <p role="alert">{t(`surveys.problem.${list.problem}`)}</p>
          <button type="button" onClick={() => void reloadList()}>
            {t('surveys.retry')}
          </button>
        </>
      )}
      {list?.kind === 'loaded' &&
        (list.surveys.length === 0 ? (
          <p>{t('surveys.none')}</p>
        ) : (
          <ul className="survey-list">
            {list.surveys.map((each) => (
              <li key={each.id}>
                <button
                  type="button"
                  aria-pressed={each.id === selectedId}
                  onClick={() => select(each.id)}
                >
                  {each.title}
                </button>
                <span>
                  {t(`surveys.state.${each.state}`)}
                  {each.state !== 'draft' && ` · ${t('surveys.listCounts', each.counts)}`}
                </span>
              </li>
            ))}
          </ul>
        ))}

      {editing !== null && peopleProblem !== null && (
        <>
          <p role="alert">
            {t('surveys.peopleFailed', { reason: t(`people.problem.${peopleProblem}`) })}
          </p>
          <button type="button" onClick={() => void reloadPeople()}>
            {t('surveys.retry')}
          </button>
        </>
      )}
      {editing !== null && (editing === 'new' || survey !== null) && (
        <SurveyForm
          key={editing === 'new' ? 'new' : survey?.id}
          survey={editing === 'new' ? null : survey}
          people={people}
          teams={teams}
          loadTeamMembers={loadTeamMembers}
          onSave={(fields) => void save(fields)}
          onCancel={() => setEditing(null)}
          busy={busy || !peopleReady}
        />
      )}

      {editing === null && selectedId !== null && (
        <>
          {detail === null && <p role="status">{t('surveys.loadingOne')}</p>}
          {detail?.kind === 'failed' && (
            <>
              <p role="alert">{t(`surveys.problem.${detail.problem}`)}</p>
              <button type="button" onClick={() => void reloadDetail(selectedId)}>
                {t('surveys.retry')}
              </button>
            </>
          )}
          {survey !== null && (
            <SurveyDetail
              survey={survey}
              busy={busy}
              onEdit={() => {
                setProblem(null);
                setEditing('draft');
              }}
              onOpen={() => void act('open', openSurvey)}
              onClose={() => void act('close', closeSurvey)}
              onRemind={() => void act('remind', remindSurvey)}
              onDelete={() => void act('delete', deleteSurvey)}
            />
          )}
        </>
      )}
    </section>
  );
}
