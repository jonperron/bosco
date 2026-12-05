-- Unqualified on purpose: the module role's search_path puts it in module_tasks.
-- author_manager_id and person_id are core ids; no foreign key, the module cannot see core.
-- Dates and times as the manager entered them: no time zone.
CREATE TABLE "task" (
  "id" uuid PRIMARY KEY,
  "author_manager_id" uuid NOT NULL,
  "person_id" uuid,
  "title" text NOT NULL,
  "notes" text DEFAULT '' NOT NULL,
  "due_date" date,
  "start_time" time,
  "duration_minutes" integer,
  "done_at" timestamp with time zone,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "task_time_needs_date" CHECK ("start_time" IS NULL OR "due_date" IS NOT NULL),
  CONSTRAINT "task_duration_needs_time" CHECK ("duration_minutes" IS NULL OR "start_time" IS NOT NULL),
  CONSTRAINT "task_title_length" CHECK (char_length("title") BETWEEN 1 AND 200),
  CONSTRAINT "task_notes_length" CHECK (char_length("notes") <= 4000),
  CONSTRAINT "task_start_time_step" CHECK (
    "start_time" IS NULL OR (EXTRACT(MINUTE FROM "start_time")::integer % 15 = 0
      AND EXTRACT(SECOND FROM "start_time") = 0)
  ),
  CONSTRAINT "task_duration_step" CHECK (
    "duration_minutes" IS NULL OR ("duration_minutes" BETWEEN 15 AND 1440
      AND "duration_minutes" % 15 = 0)
  )
);
--> statement-breakpoint
CREATE INDEX "task_author_due_idx" ON "task" ("author_manager_id", "due_date");
--> statement-breakpoint
CREATE INDEX "task_person_idx" ON "task" ("person_id");
