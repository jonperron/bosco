import { useId, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { Person } from '../people/people-api';
import type { Team } from '../teams/teams-api';
import type { Language, Question, Survey, SurveyFields } from './surveys-api';

const MAX_QUESTIONS = 20;
/** The API refuses a survey with more recipients (422). */
const MAX_RECIPIENTS = 100;
const KINDS: readonly Question['kind'][] = ['scale', 'choice', 'text'];

/** A question as edited: a choice's options as one text, one option per line. */
interface DraftQuestion {
  key: number;
  kind: Question['kind'];
  prompt: string;
  options: string;
}

let nextKey = 0;
const draftOf = (question: Question): DraftQuestion => ({
  key: nextKey++,
  kind: question.kind,
  prompt: question.prompt,
  options: (question.options ?? []).join('\n'),
});
const blankQuestion = (): DraftQuestion => draftOf({ kind: 'scale', prompt: '' });

function questionOf(draft: DraftQuestion): Question {
  if (draft.kind !== 'choice') return { kind: draft.kind, prompt: draft.prompt.trim() };
  const options = draft.options
    .split('\n')
    .map((option) => option.trim())
    .filter((option) => option !== '');
  return { kind: 'choice', prompt: draft.prompt.trim(), options };
}

interface SurveyFormProps {
  /** The draft to edit; null for a new survey. */
  survey: Survey | null;
  /** The people I manage now: the recipients to pick from. */
  people: Person[];
  teams: Team[];
  /** The ids of a team's current members; null when they could not be read. */
  loadTeamMembers: (teamId: string) => Promise<string[] | null>;
  onSave: (fields: SurveyFields) => void;
  onCancel: () => void;
  /** A save is on its way: the button waits, so a double click makes one draft. */
  busy: boolean;
}

/** Creates or edits a draft: title, language, closing day, questions and recipients. */
export default function SurveyForm({
  survey,
  people,
  teams,
  loadTeamMembers,
  onSave,
  onCancel,
  busy,
}: SurveyFormProps) {
  const { t } = useTranslation();
  const headingId = useId();
  const recipientsId = useId();
  const [title, setTitle] = useState(survey?.title ?? '');
  const [language, setLanguage] = useState<Language>(survey?.language ?? 'fr');
  const [closesOn, setClosesOn] = useState(survey?.closesOn ?? '');
  const [questions, setQuestions] = useState<DraftQuestion[]>(() =>
    survey === null || survey.questions.length === 0
      ? [blankQuestion()]
      : survey.questions.map(draftOf),
  );
  const [personIds, setPersonIds] = useState<string[]>(survey?.personIds ?? []);
  const [teamId, setTeamId] = useState('');
  const [teamFailed, setTeamFailed] = useState(false);

  const change = (key: number, fields: Partial<DraftQuestion>) =>
    setQuestions((all) => all.map((each) => (each.key === key ? { ...each, ...fields } : each)));

  function toggle(personId: string, picked: boolean) {
    setPersonIds((all) => (picked ? [...all, personId] : all.filter((each) => each !== personId)));
  }

  async function addTeam() {
    const members = await loadTeamMembers(teamId);
    setTeamFailed(members === null);
    if (members !== null) {
      setPersonIds((all) => [...all, ...members.filter((id) => !all.includes(id))]);
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    onSave({
      title: title.trim(),
      language,
      closesOn: closesOn === '' ? null : closesOn,
      questions: questions.map(questionOf),
      // Someone handed over since the draft was saved is dropped here, not sent and refused.
      personIds: personIds.filter((id) => people.some((person) => person.id === id)),
    });
  }

  return (
    <form className="survey-form" aria-labelledby={headingId} onSubmit={submit}>
      <h3 id={headingId}>{t(survey === null ? 'surveys.form.new' : 'surveys.form.edit')}</h3>
      <label>
        {t('surveys.form.title')}
        <input
          value={title}
          onChange={(event) => setTitle(event.target.value)}
          required
          maxLength={200}
          autoFocus
        />
      </label>
      <label>
        {t('surveys.form.language')}
        <select
          value={language}
          onChange={(event) => setLanguage(event.target.value === 'en' ? 'en' : 'fr')}
        >
          <option value="fr">{t('surveys.language.fr')}</option>
          <option value="en">{t('surveys.language.en')}</option>
        </select>
      </label>
      <label>
        {t('surveys.form.closesOn')}
        <input type="date" value={closesOn} onChange={(event) => setClosesOn(event.target.value)} />
      </label>

      <ol className="survey-questions">
        {questions.map((question, index) => (
          <li key={question.key}>
            <fieldset>
              <legend>{t('surveys.form.question', { number: index + 1 })}</legend>
              <label>
                {t('surveys.form.prompt')}
                <input
                  value={question.prompt}
                  onChange={(event) => change(question.key, { prompt: event.target.value })}
                  required
                  maxLength={500}
                />
              </label>
              <label>
                {t('surveys.form.kind')}
                <select
                  value={question.kind}
                  onChange={(event) =>
                    change(question.key, {
                      kind: KINDS.find((kind) => kind === event.target.value) ?? 'scale',
                    })
                  }
                >
                  {KINDS.map((kind) => (
                    <option key={kind} value={kind}>
                      {t(`surveys.kind.${kind}`)}
                    </option>
                  ))}
                </select>
              </label>
              {question.kind === 'choice' && (
                <label>
                  {t('surveys.form.options')}
                  <textarea
                    value={question.options}
                    onChange={(event) => change(question.key, { options: event.target.value })}
                    required
                  />
                </label>
              )}
              {questions.length > 1 && (
                <button
                  type="button"
                  onClick={() => setQuestions((all) => all.filter((each) => each !== question))}
                >
                  {t('surveys.form.removeQuestion', { number: index + 1 })}
                </button>
              )}
            </fieldset>
          </li>
        ))}
      </ol>
      {questions.length < MAX_QUESTIONS && (
        <button type="button" onClick={() => setQuestions((all) => [...all, blankQuestion()])}>
          {t('surveys.form.addQuestion')}
        </button>
      )}

      <fieldset aria-describedby={recipientsId}>
        <legend>{t('surveys.form.recipients')}</legend>
        <p id={recipientsId}>{t('surveys.form.recipientsHint', { count: personIds.length })}</p>
        {teams.length > 0 && (
          <div className="survey-team-pick">
            <label>
              {t('surveys.form.team')}
              <select value={teamId} onChange={(event) => setTeamId(event.target.value)}>
                <option value="">{t('surveys.form.noTeam')}</option>
                {teams.map((team) => (
                  <option key={team.id} value={team.id}>
                    {team.name}
                  </option>
                ))}
              </select>
            </label>
            <button type="button" disabled={teamId === ''} onClick={() => void addTeam()}>
              {t('surveys.form.addTeam')}
            </button>
          </div>
        )}
        {teamFailed && <p role="alert">{t('surveys.form.teamFailed')}</p>}
        {personIds.length > MAX_RECIPIENTS && (
          <p role="alert">{t('surveys.form.tooManyRecipients')}</p>
        )}
        {people.length === 0 ? (
          <p>{t('surveys.form.noPeople')}</p>
        ) : (
          <ul className="survey-recipients">
            {people.map((person) => (
              <li key={person.id}>
                <label>
                  <input
                    type="checkbox"
                    checked={personIds.includes(person.id)}
                    onChange={(event) => toggle(person.id, event.target.checked)}
                  />
                  {person.displayName}
                </label>
              </li>
            ))}
          </ul>
        )}
      </fieldset>

      <div className="survey-actions">
        <button type="submit" disabled={busy || personIds.length > MAX_RECIPIENTS}>
          {t('surveys.form.save')}
        </button>
        <button type="button" onClick={onCancel}>
          {t('surveys.form.cancel')}
        </button>
      </div>
    </form>
  );
}
