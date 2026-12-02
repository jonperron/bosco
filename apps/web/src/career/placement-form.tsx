import { useEffect, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import type { CareerProblem } from './one-on-ones-api';
import CareerProblemMessage from './problem-message';
import { loadPath } from './training-api';
import type { CareerPath, PathSummary, Placement, PlacementFields } from './training-api';

interface PlacementFormProps {
  paths: PathSummary[];
  placement: Placement | null;
  /** The placement's path, already loaded. */
  path: CareerPath | null;
  /** Resolves to null on success. */
  onSubmit: (fields: PlacementFields) => Promise<CareerProblem | null>;
  onCancel?: () => void;
  /** The plan builder needs a target level to measure gaps to. */
  targetRequired?: boolean;
  submitLabel?: string;
}

/** Puts the person on a career path: the path, their level now and the goal. */
export default function PlacementForm({
  paths,
  placement,
  path,
  onSubmit,
  onCancel,
  targetRequired = false,
  submitLabel,
}: PlacementFormProps) {
  const { t } = useTranslation();
  const [pathId, setPathId] = useState(placement?.pathId ?? paths[0]?.id ?? '');
  const [levels, setLevels] = useState(path?.id === pathId ? path.levels : null);
  const [currentLevelId, setCurrentLevelId] = useState(placement?.currentLevelId ?? '');
  const [targetLevelId, setTargetLevelId] = useState(placement?.targetLevelId ?? '');
  const [targetDate, setTargetDate] = useState(placement?.targetDate ?? '');
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [sending, setSending] = useState(false);

  // Another path picked: its levels replace the list, and the picks restart from them.
  useEffect(() => {
    if (pathId === '' || levels !== null) return;
    let current = true;
    void loadPath(pathId).then((loaded) => {
      if (!current) return;
      if (loaded.kind === 'failed') setProblem(loaded.problem);
      else setLevels(loaded.value.levels);
    });
    return () => {
      current = false;
    };
  }, [pathId, levels]);

  const pick = (id: string) => {
    setPathId(id);
    setLevels(path?.id === id ? path.levels : null);
    setCurrentLevelId('');
    setTargetLevelId('');
  };

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (pathId === '' || currentLevelId === '' || (targetRequired && targetLevelId === '')) return;
    setSending(true);
    const outcome = await onSubmit({
      pathId,
      currentLevelId,
      targetLevelId: targetLevelId === '' ? null : targetLevelId,
      targetDate: targetDate === '' ? null : targetDate,
    });
    setSending(false);
    setProblem(outcome);
  };

  return (
    <form aria-label={t('career.placement.form')} onSubmit={(event) => void handleSubmit(event)}>
      <label>
        {t('career.placement.path')}
        <select required value={pathId} onChange={(event) => pick(event.target.value)}>
          {paths.map((option) => (
            <option key={option.id} value={option.id}>
              {option.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('career.placement.current')}
        <select
          required
          value={currentLevelId}
          disabled={levels === null}
          onChange={(event) => setCurrentLevelId(event.target.value)}
        >
          <option value="">{t('career.placement.pick')}</option>
          {levels?.map((level) => (
            <option key={level.id} value={level.id}>
              {level.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('career.placement.target')}
        <select
          required={targetRequired}
          value={targetLevelId}
          disabled={levels === null}
          onChange={(event) => setTargetLevelId(event.target.value)}
        >
          <option value="">{t('career.placement.noTarget')}</option>
          {levels?.map((level) => (
            <option key={level.id} value={level.id}>
              {level.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        {t('career.placement.date')}
        <input
          type="date"
          value={targetDate}
          onChange={(event) => setTargetDate(event.target.value)}
        />
      </label>
      {problem !== null && <CareerProblemMessage problem={problem} />}
      <button type="submit" disabled={sending || levels === null}>
        {submitLabel ?? t('career.placement.submit')}
      </button>
      {onCancel !== undefined && (
        <button type="button" onClick={onCancel}>
          {t('career.training.form.cancel')}
        </button>
      )}
    </form>
  );
}
