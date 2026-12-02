import { useId, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { CareerProblem } from './one-on-ones-api';
import PlacementForm from './placement-form';
import CareerProblemMessage from './problem-message';
import { removeSkill, saveSkill, savePlacement } from './training-api';
import type { PlacementFields, TrainingView } from './training-api';
import { useFormatDay } from './use-format-date';

interface SkillsSectionProps {
  personId: string;
  name: string;
  view: TrainingView;
  /** A write succeeded: the tab reloads. */
  onChanged: () => Promise<void>;
}

const LEVELS = [1, 2, 3, 4, 5];

/** Five dots, the first `level` filled; the text next to them carries the meaning. */
function Dots({ level }: { level: number }) {
  const dots = LEVELS.map((dot) => (dot <= level ? '●' : '○')).join('');
  return <span aria-hidden="true">{dots}</span>;
}

/** The person's career path, and the skills to grow towards its goal level. */
export default function SkillsSection({ personId, name, view, onChanged }: SkillsSectionProps) {
  const { t } = useTranslation();
  const formatDay = useFormatDay();
  const [placing, setPlacing] = useState(false);
  const [competencyId, setCompetencyId] = useState('');
  const [nowLevel, setNowLevel] = useState('1');
  const [targetLevel, setTargetLevel] = useState('2');
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [sending, setSending] = useState(false);
  const [notice, setNotice] = useState('');
  const headingId = useId();
  const { placement, path, paths, skills } = view;
  const competencies = path?.competencies ?? [];
  const levelName = (id: string | null) => path?.levels.find((level) => level.id === id)?.name;
  const competencyName = (id: string) =>
    competencies.find((competency) => competency.id === id)?.name ?? t('career.skills.offPath');

  const place = async (fields: PlacementFields): Promise<CareerProblem | null> => {
    const outcome = await savePlacement(personId, fields);
    if (outcome === null) {
      setPlacing(false);
      await onChanged();
    }
    return outcome;
  };

  // One write at a time: its outcome replaces the last alert.
  const run = async (call: () => Promise<CareerProblem | null>, done: string) => {
    setSending(true);
    setNotice('');
    const outcome = await call();
    setSending(false);
    setProblem(outcome);
    if (outcome === null) setNotice(done);
    if (outcome === null || outcome === 'skill_not_found') await onChanged();
  };

  const submitSkill = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (competencyId === '') return;
    void run(
      () =>
        saveSkill(personId, competencyId, {
          nowLevel: Number(nowLevel),
          targetLevel: Number(targetLevel),
          draft: false,
        }),
      t('career.skills.saved'),
    );
  };

  const levelSelect = (label: string, value: string, set: (level: string) => void) => (
    <label>
      {label}
      <select value={value} onChange={(event) => set(event.target.value)}>
        {LEVELS.map((level) => (
          <option key={level} value={level}>
            {level}
          </option>
        ))}
      </select>
    </label>
  );

  return (
    <section aria-labelledby={headingId}>
      <h4 id={headingId}>{t('career.skills.title')}</h4>
      <p role="status">{notice}</p>
      {placement === null || path === null ? (
        <p>{t('career.placement.none', { name })}</p>
      ) : (
        <p>
          {t('career.placement.summary', {
            path: path.name,
            current: levelName(placement.currentLevelId) ?? t('career.placement.levelUnknown'),
            target: levelName(placement.targetLevelId) ?? t('career.placement.noTarget'),
          })}
          {placement.targetDate !== null &&
            ` · ${t('career.placement.by', { date: formatDay(placement.targetDate) })}`}{' '}
          {!placing && (
            <button type="button" onClick={() => setPlacing(true)}>
              {t('career.placement.change')}
            </button>
          )}
        </p>
      )}
      {paths.length === 0 && placement === null && <p>{t('career.placement.noPaths')}</p>}
      {paths.length > 0 && (placement === null || placing) && (
        <PlacementForm
          paths={paths}
          placement={placement}
          path={path}
          onSubmit={place}
          onCancel={placement === null ? undefined : () => setPlacing(false)}
        />
      )}
      {skills.length === 0 ? (
        <p>{t('career.skills.empty')}</p>
      ) : (
        <ul aria-labelledby={headingId}>
          {skills.map((skill) => (
            <li key={skill.competencyId}>
              {competencyName(skill.competencyId)}: <Dots level={skill.nowLevel} />{' '}
              {t('career.skills.levels', { now: skill.nowLevel, target: skill.targetLevel })}{' '}
              <Dots level={skill.targetLevel} />
              {skill.draft && ` · ${t('career.training.draft')}`}{' '}
              <button
                type="button"
                disabled={sending}
                aria-label={t('career.skills.remove', {
                  name: competencyName(skill.competencyId),
                })}
                onClick={() =>
                  void run(
                    () => removeSkill(personId, skill.competencyId),
                    t('career.skills.removed'),
                  )
                }
              >
                {t('career.skills.removeButton')}
              </button>
            </li>
          ))}
        </ul>
      )}
      {competencies.length > 0 && (
        <form aria-label={t('career.skills.form')} onSubmit={submitSkill}>
          <label>
            {t('career.skills.competency')}
            <select
              required
              value={competencyId}
              onChange={(event) => setCompetencyId(event.target.value)}
            >
              <option value="">{t('career.placement.pick')}</option>
              {competencies.map((competency) => (
                <option key={competency.id} value={competency.id}>
                  {competency.name}
                </option>
              ))}
            </select>
          </label>
          {levelSelect(t('career.skills.now'), nowLevel, setNowLevel)}
          {levelSelect(t('career.skills.target'), targetLevel, setTargetLevel)}
          <button type="submit" disabled={sending}>
            {t('career.skills.submit')}
          </button>
        </form>
      )}
      {problem !== null && <CareerProblemMessage problem={problem} />}
    </section>
  );
}
