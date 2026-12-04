import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import { useTranslation } from 'react-i18next';

import GapTable, { gapLabel, rowNote } from './gap-table';
import type { CareerProblem, Loaded } from './one-on-ones-api';
import PlacementForm from './placement-form';
import { MAX_PICKS, loadGap, loadPlanStart, savePlan } from './plan-builder-api';
import type { Gap, PlanBody, PlanResult, PlanStart, PlanTarget } from './plan-builder-api';
import PlanItems from './plan-items';
import type { PlanItem } from './plan-items';
import CareerProblemMessage from './problem-message';
import type { PlacementFields, TrainingItemFields } from './training-api';

const STEPS = [1, 2, 3, 4] as const;

/** Every item of the flow is saved as a draft: the API takes no draft field. */
function planItem(fields: TrainingItemFields): PlanBody['trainingItems'][number] {
  const { year, title, type, competencyId, whenText, costCents, budgetTeamId, status } = fields;
  return { year, title, type, competencyId, whenText, costCents, budgetTeamId, status };
}
type Step = (typeof STEPS)[number];

interface PlanBuilderProps {
  personId: string;
  name: string;
  /** The plan was saved: the training plan can reload. */
  onSaved?: () => void;
  /** The builder was just opened by a button: its heading takes keyboard focus. */
  focusOnOpen?: boolean;
  /** The heading level that fits where the builder sits (3 under a section's h2). */
  headingLevel?: 3 | 4;
}

/** The four-step plan builder for one person: target, gap analysis, picks, agree and save. */
export default function PlanBuilder({
  personId,
  name,
  onSaved,
  focusOnOpen = false,
  headingLevel = 4,
}: PlanBuilderProps) {
  const { t } = useTranslation();
  const [step, setStep] = useState<Step>(1);
  const [start, setStart] = useState<Loaded<PlanStart> | null>(null);
  const [target, setTarget] = useState<PlanTarget | null>(null);
  const [gap, setGap] = useState<Loaded<Gap> | null>(null);
  const [picked, setPicked] = useState<string[]>([]);
  // Kept here until the save, which writes them as drafts.
  const [items, setItems] = useState<PlanItem[]>([]);
  const [agendaText, setAgendaText] = useState('');
  // Until the manager types in it, the agenda text follows the picks.
  const [agendaEdited, setAgendaEdited] = useState(false);
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<CareerProblem | null>(null);
  const [saved, setSaved] = useState<PlanResult | null>(null);
  // The save is not idempotent: a second click before the re-render must not send it again.
  const inFlight = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const moved = useRef(focusOnOpen);
  const latestGap = useRef(0);
  const headingId = useId();
  const countId = useId();

  useEffect(() => {
    let current = true;
    void loadPlanStart(personId).then((loaded) => {
      if (current) setStart(loaded);
    });
    return () => {
      current = false;
    };
  }, [personId]);

  // Each step change, and the save (its button is gone), moves keyboard focus to the heading.
  // A layout effect, in the same commit: a passive one runs after paint, leaving focus on body.
  useLayoutEffect(() => {
    if (moved.current) heading.current?.focus();
  }, [step, saved]);

  const go = (next: Step) => {
    moved.current = true;
    setProblem(null);
    setStep(next);
  };

  const reloadGap = useCallback(
    async (wanted: PlanTarget) => {
      // Only the latest load may set the gap: an older answer arriving late is dropped.
      const load = ++latestGap.current;
      const loaded = await loadGap(personId, wanted);
      if (load !== latestGap.current) return;
      setGap(loaded);
      if (loaded.kind === 'loaded') {
        // An edited assessment can close a gap: a pick that is no longer pickable goes.
        const pickable = new Set(
          loaded.value.rows.flatMap((row) => ((row.gap ?? 0) > 0 ? [row.competencyId] : [])),
        );
        setPicked((ids) => ids.filter((id) => pickable.has(id)));
      }
    },
    [personId],
  );

  const chooseTarget = async (fields: PlacementFields): Promise<CareerProblem | null> => {
    if (fields.targetLevelId === null) return 'level_not_found';
    // Not written here: the final save writes this target as the placement.
    // Back to step 1 shows what was chosen.
    if (start?.kind === 'loaded')
      setStart({ kind: 'loaded', value: { ...start.value, placement: fields } });
    // Restated so its type narrows to the non-null target checked above.
    const wanted = { ...fields, targetLevelId: fields.targetLevelId };
    setTarget(wanted);
    setGap(null);
    go(2);
    await reloadGap(wanted);
    return null;
  };

  const rows = gap?.kind === 'loaded' ? gap.value.rows : [];
  const pickedRows = rows.filter((row) => picked.includes(row.competencyId));

  const toAgree = () => {
    // An item may only grow a picked skill: a link to one unpicked since goes.
    setItems((kept) =>
      kept.map((item) =>
        item.fields.competencyId === null || picked.includes(item.fields.competencyId)
          ? item
          : { ...item, fields: { ...item.fields, competencyId: null } },
      ),
    );
    if (!agendaEdited) {
      const skills = pickedRows.map((row) => row.name).join(', ');
      setAgendaText(
        (skills === ''
          ? t('career.plan.agendaEmpty')
          : t('career.plan.agendaDefault', { skills })
        ).slice(0, 500),
      );
    }
    go(4);
  };

  const save = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (target === null || inFlight.current) return;
    if (agendaText.trim() === '') {
      setProblem('invalid');
      return;
    }
    inFlight.current = true;
    setSaving(true);
    setProblem(null);
    const outcome = await savePlan(personId, {
      ...target,
      competencyIds: picked,
      trainingItems: items.map(({ fields }) => planItem(fields)),
      agendaText: agendaText.trim(),
    });
    inFlight.current = false;
    setSaving(false);
    if (outcome.kind === 'failed') {
      setProblem(outcome.problem);
      return;
    }
    setSaved(outcome.value);
    onSaved?.();
  };

  const Heading = headingLevel === 3 ? 'h3' : 'h4';

  return (
    <section className="plan-builder" aria-labelledby={headingId}>
      <ol className="plan-steps" aria-label={t('career.plan.steps')}>
        {STEPS.map((each) => (
          <li key={each} aria-current={each === step ? 'step' : undefined}>
            {t(`career.plan.step${each}`)}
          </li>
        ))}
      </ol>
      <Heading id={headingId} ref={heading} tabIndex={-1}>
        {t('career.plan.stepTitle', { step, name, title: t(`career.plan.step${step}`) })}
      </Heading>

      {step === 1 && (
        <>
          <p role="status">{start === null ? t('career.plan.loading') : ''}</p>
          {start?.kind === 'failed' && <CareerProblemMessage problem={start.problem} />}
          {start?.kind === 'loaded' && start.value.paths.length === 0 && (
            <p>{t('career.placement.noPaths')}</p>
          )}
          {start?.kind === 'loaded' && start.value.paths.length > 0 && (
            <PlacementForm
              paths={start.value.paths}
              placement={start.value.placement}
              path={start.value.path}
              targetRequired
              submitLabel={t('career.plan.next')}
              onSubmit={chooseTarget}
            />
          )}
        </>
      )}

      {step === 2 && (
        <>
          <p>{t('career.plan.gapHint')}</p>
          <p role="status">{gap === null ? t('career.plan.loadingGap') : ''}</p>
          {gap?.kind === 'failed' && <CareerProblemMessage problem={gap.problem} />}
          {gap?.kind === 'loaded' && rows.length === 0 && <p>{t('career.plan.noRows')}</p>}
          {gap?.kind === 'loaded' && rows.length > 0 && target !== null && (
            <GapTable personId={personId} rows={rows} onAssessed={() => reloadGap(target)} />
          )}
          <button type="button" onClick={() => go(1)}>
            {t('career.plan.back')}
          </button>
          <button type="button" disabled={gap?.kind !== 'loaded'} onClick={() => go(3)}>
            {t('career.plan.next')}
          </button>
        </>
      )}

      {step === 3 && (
        <>
          <fieldset>
            <legend>{t('career.plan.pickLegend', { max: MAX_PICKS })}</legend>
            <p id={countId} role="status">
              {t('career.plan.pickedCount', { count: picked.length, max: MAX_PICKS })}
            </p>
            {!rows.some((row) => (row.gap ?? 0) > 0) && <p>{t('career.plan.noPickable')}</p>}
            <ul>
              {rows.map((row) => {
                const pickable = row.gap !== null && row.gap > 0;
                const checked = picked.includes(row.competencyId);
                return (
                  <li key={row.competencyId} className={row.talkItThrough ? 'gap-talk' : undefined}>
                    {pickable ? (
                      <label>
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={!checked && picked.length >= MAX_PICKS}
                          aria-describedby={countId}
                          onChange={() =>
                            setPicked((ids) =>
                              checked
                                ? ids.filter((id) => id !== row.competencyId)
                                : [...ids, row.competencyId],
                            )
                          }
                        />
                        {row.name} · {gapLabel(t, row.gap)}
                      </label>
                    ) : (
                      <span>
                        {row.name} · {row.gap === null ? rowNote(t, row) : gapLabel(t, row.gap)}
                      </span>
                    )}
                    {pickable && row.talkItThrough && (
                      <span className="row-sub">{rowNote(t, row)}</span>
                    )}
                  </li>
                );
              })}
            </ul>
          </fieldset>
          <button type="button" onClick={() => go(2)}>
            {t('career.plan.back')}
          </button>
          <button type="button" onClick={toAgree}>
            {t('career.plan.next')}
          </button>
        </>
      )}

      {step === 4 && saved !== null && (
        <p role="status">
          {t('career.plan.saved', { count: saved.skills.length, name })}
          {saved.trainingItems.length > 0 &&
            ` ${t('career.plan.savedItems', { count: saved.trainingItems.length })}`}
        </p>
      )}
      {step === 4 && saved === null && (
        <>
          {pickedRows.length === 0 ? (
            <p>{t('career.plan.noPicks')}</p>
          ) : (
            <ul aria-label={t('career.plan.pickedList')}>
              {pickedRows.map((row) => (
                <li key={row.competencyId}>
                  {t('career.plan.pickedSkill', {
                    name: row.name,
                    now: Math.min(row.selfLevel ?? 0, row.managerLevel ?? 0),
                    target: row.expectedLevel,
                  })}
                </li>
              ))}
            </ul>
          )}
          <PlanItems
            items={items}
            onChange={setItems}
            competencies={pickedRows.map((row) => ({ id: row.competencyId, name: row.name }))}
            teams={start?.kind === 'loaded' ? start.value.teams : []}
            disabled={saving}
            headingLevel={headingLevel === 3 ? 4 : 5}
          />
          <form aria-label={t('career.plan.step4')} onSubmit={(event) => void save(event)}>
            <label>
              {t('career.plan.agenda')}
              <textarea
                required
                maxLength={500}
                value={agendaText}
                onChange={(event) => {
                  setAgendaEdited(true);
                  setAgendaText(event.target.value);
                }}
              />
            </label>
            <p>{t('career.plan.saveHint')}</p>
            {problem !== null && <CareerProblemMessage problem={problem} />}
            <button type="button" disabled={saving} onClick={() => go(3)}>
              {t('career.plan.back')}
            </button>
            <button type="submit" disabled={saving}>
              {saving ? t('career.plan.saving') : t('career.plan.save')}
            </button>
          </form>
        </>
      )}
    </section>
  );
}
