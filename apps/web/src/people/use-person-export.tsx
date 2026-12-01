import { useState } from 'react';
import { useTranslation } from 'react-i18next';

import { exportFileName, saveFile } from './export-file';
import { exportPerson } from './people-api';
import type { Problem } from './people-api';
import ProblemMessage from './problem-message';

export type ExportState = 'pending' | 'done' | Problem | null;

/** Downloads a person's GDPR export (one I manage, or myself); resolves to the problem, if any. */
export function usePersonExport(): [
  ExportState,
  (id: string, name: string) => Promise<Problem | null>,
] {
  const [state, setState] = useState<ExportState>(null);
  const run = async (id: string, name: string): Promise<Problem | null> => {
    setState('pending');
    const result = await exportPerson(id);
    if (result.kind === 'failed') {
      setState(result.problem);
      return result.problem;
    }
    try {
      saveFile(result.file, exportFileName(name));
      setState('done');
      return null;
    } catch {
      // The browser refused the download (a blocked object URL): say so, never stay pending.
      setState('failed');
      return 'failed';
    }
  };
  return [state, run];
}

/** The progress, outcome or problem of the last export. */
export function ExportStatus({ state, name }: { state: ExportState; name: string }) {
  const { t } = useTranslation();
  if (state === null) return null;
  return (
    <>
      {/* Added on the first export, then kept: the later "done" is announced as a change. */}
      <p role="status">
        {state === 'pending' && t('people.export.pending')}
        {state === 'done' && t('people.export.done', { name })}
      </p>
      {state !== 'pending' && state !== 'done' && (
        <ProblemMessage action="export" problem={state} />
      )}
    </>
  );
}
