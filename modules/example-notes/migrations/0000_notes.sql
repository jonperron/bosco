-- Unqualified on purpose: the module role's search_path puts it in module_example_notes.
-- person_id and author_manager_id are core ids; no foreign key, the module cannot see core.
CREATE TABLE "note" (
  "id" uuid PRIMARY KEY,
  "person_id" uuid NOT NULL,
  "author_manager_id" uuid NOT NULL,
  "ciphertext" bytea NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "archived_at" timestamp with time zone
);
--> statement-breakpoint
CREATE INDEX "note_person_idx" ON "note" ("person_id", "created_at");
