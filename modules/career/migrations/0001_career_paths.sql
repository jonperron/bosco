-- Unqualified on purpose: the module role's search_path puts every table in module_career.
-- edited_by holds a core manager id with no foreign key: the module never reads core.
CREATE TABLE "career_path" (
  "id" uuid PRIMARY KEY,
  "name" text NOT NULL,
  "edited_by" uuid NOT NULL,
  "edited_at" timestamp with time zone NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE TABLE "career_level" (
  "id" uuid PRIMARY KEY,
  "path_id" uuid NOT NULL REFERENCES "career_path" ("id") ON DELETE CASCADE,
  "position" integer NOT NULL,
  "name" text NOT NULL,
  "edited_by" uuid NOT NULL,
  "edited_at" timestamp with time zone NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE INDEX "career_level_path_idx" ON "career_level" ("path_id", "position");
--> statement-breakpoint
CREATE TABLE "career_competency" (
  "id" uuid PRIMARY KEY,
  "path_id" uuid NOT NULL REFERENCES "career_path" ("id") ON DELETE CASCADE,
  "position" integer NOT NULL,
  "name" text NOT NULL,
  "hint" text DEFAULT '' NOT NULL,
  "edited_by" uuid NOT NULL,
  "edited_at" timestamp with time zone NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE INDEX "career_competency_path_idx" ON "career_competency" ("path_id", "position");
--> statement-breakpoint
CREATE TABLE "career_expectation" (
  "id" uuid PRIMARY KEY,
  "level_id" uuid NOT NULL REFERENCES "career_level" ("id") ON DELETE CASCADE,
  "competency_id" uuid NOT NULL REFERENCES "career_competency" ("id") ON DELETE CASCADE,
  "expected_level" smallint NOT NULL CHECK ("expected_level" BETWEEN 1 AND 5),
  "description" text NOT NULL,
  "edited_by" uuid NOT NULL,
  "edited_at" timestamp with time zone NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL,
  UNIQUE ("level_id", "competency_id")
);
--> statement-breakpoint
CREATE INDEX "career_expectation_competency_idx" ON "career_expectation" ("competency_id");
