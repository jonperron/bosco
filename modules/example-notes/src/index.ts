import { fileURLToPath } from 'node:url';

import type { ModuleManifest } from '@bosco/module-sdk';

import { ArchiveOnHandover } from './handed-over.handler.js';
import { NotesController } from './notes.controller.js';
import { eraseNotesOf, handOverNotes, NotesGdpr } from './notes.gdpr.js';
import { NotesService } from './notes.service.js';

/** The example module: encrypted 1:1 notes, archived when the person changes manager. */
export const exampleNotesModule: ModuleManifest = {
  name: 'example-notes',
  version: '0.0.1',
  rights: ['people:read', 'crypto', 'events:subscribe'],
  controllers: [NotesController],
  providers: [NotesService],
  events: { 'person.handed-over': ArchiveOnHandover },
  gdpr: NotesGdpr,
  gdprErase: eraseNotesOf,
  gdprNoteHandover: handOverNotes,
  // Same relative path from src/ and dist/.
  migrationsFolder: fileURLToPath(new URL('../migrations', import.meta.url)),
};
