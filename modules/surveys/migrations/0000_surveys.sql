-- Unqualified on purpose: the module role's search_path puts it in module_surveys.
-- author_manager_id and person_id are core ids; no foreign key, the module cannot see core.
CREATE TABLE "survey" (
  "id" uuid PRIMARY KEY,
  "author_manager_id" uuid NOT NULL,
  "title" text NOT NULL,
  "language" text NOT NULL,
  "questions" jsonb NOT NULL,
  "closes_on" date,
  "state" text DEFAULT 'draft' NOT NULL,
  "opened_at" timestamp with time zone,
  "closed_at" timestamp with time zone,
  "reminded_at" timestamp with time zone,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "survey_title_length" CHECK (char_length("title") BETWEEN 1 AND 200),
  CONSTRAINT "survey_language" CHECK ("language" IN ('fr', 'en')),
  CONSTRAINT "survey_state" CHECK ("state" IN ('draft', 'open', 'closed')),
  CONSTRAINT "survey_questions_count" CHECK (
    jsonb_typeof("questions") = 'array' AND jsonb_array_length("questions") BETWEEN 1 AND 20
  )
);
--> statement-breakpoint
CREATE INDEX "survey_author_idx" ON "survey" ("author_manager_id");
--> statement-breakpoint
-- One row per person asked. The token is stored as its SHA-256 only, cleared once used.
CREATE TABLE "recipient" (
  "id" uuid PRIMARY KEY,
  "survey_id" uuid NOT NULL REFERENCES "survey" ("id") ON DELETE CASCADE,
  "person_id" uuid NOT NULL,
  "token_hash" bytea UNIQUE,
  "sent_at" timestamp with time zone,
  "last_reminded_at" timestamp with time zone,
  "answered_at" timestamp with time zone,
  CONSTRAINT "recipient_once" UNIQUE ("survey_id", "person_id")
);
--> statement-breakpoint
CREATE INDEX "recipient_person_idx" ON "recipient" ("person_id");
--> statement-breakpoint
-- Anonymous: no recipient id and no timestamp, so the app cannot link an answer to a person
-- (a database reader still can: the answer and its recipient row share a transaction).
CREATE TABLE "answer" (
  "id" uuid PRIMARY KEY,
  "survey_id" uuid NOT NULL REFERENCES "survey" ("id") ON DELETE CASCADE,
  "answers" jsonb NOT NULL
);
--> statement-breakpoint
CREATE INDEX "answer_survey_idx" ON "answer" ("survey_id");
