-- Unqualified on purpose: the module role's search_path puts every table in module_career.
-- person_id and team_id hold core ids with no foreign key: the module never reads core. Paths,
-- levels and competencies are referenced without cascade: deleting one still in use is refused.
CREATE TABLE "career_placement" (
  "id" uuid PRIMARY KEY,
  "person_id" uuid NOT NULL UNIQUE,
  "path_id" uuid NOT NULL REFERENCES "career_path" ("id"),
  "current_level_id" uuid NOT NULL REFERENCES "career_level" ("id"),
  "target_level_id" uuid REFERENCES "career_level" ("id"),
  "target_date" date,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE TABLE "assessment" (
  "id" uuid PRIMARY KEY,
  "person_id" uuid NOT NULL,
  "competency_id" uuid NOT NULL REFERENCES "career_competency" ("id"),
  "self_level" smallint NOT NULL CHECK ("self_level" BETWEEN 1 AND 5),
  "manager_level" smallint NOT NULL CHECK ("manager_level" BETWEEN 1 AND 5),
  "assessed_on" date NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL,
  UNIQUE ("person_id", "competency_id")
);
--> statement-breakpoint
CREATE INDEX "assessment_competency_idx" ON "assessment" ("competency_id");
--> statement-breakpoint
CREATE TABLE "skill_to_grow" (
  "id" uuid PRIMARY KEY,
  "person_id" uuid NOT NULL,
  "competency_id" uuid NOT NULL REFERENCES "career_competency" ("id"),
  "now_level" smallint NOT NULL CHECK ("now_level" BETWEEN 1 AND 5),
  "target_level" smallint NOT NULL CHECK ("target_level" BETWEEN 1 AND 5),
  "draft" boolean DEFAULT false NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL,
  UNIQUE ("person_id", "competency_id")
);
--> statement-breakpoint
CREATE INDEX "skill_to_grow_competency_idx" ON "skill_to_grow" ("competency_id");
--> statement-breakpoint
CREATE TABLE "training_item" (
  "id" uuid PRIMARY KEY,
  "person_id" uuid NOT NULL,
  "year" integer NOT NULL,
  "title" text NOT NULL,
  "type" text NOT NULL CHECK ("type" IN ('course', 'conference', 'mentoring', 'on_the_job')),
  "competency_id" uuid REFERENCES "career_competency" ("id"),
  "when_text" text DEFAULT '' NOT NULL,
  "cost_cents" integer CHECK ("cost_cents" >= 0),
  "budget_team_id" uuid,
  "status" text NOT NULL CHECK ("status" IN ('planned', 'in_progress', 'done')),
  "draft" boolean DEFAULT false NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL,
  CHECK ("cost_cents" IS NULL OR "budget_team_id" IS NOT NULL)
);
--> statement-breakpoint
CREATE INDEX "training_item_person_idx" ON "training_item" ("person_id", "year");
--> statement-breakpoint
CREATE INDEX "training_item_budget_idx" ON "training_item" ("budget_team_id", "year");
--> statement-breakpoint
CREATE INDEX "training_item_competency_idx" ON "training_item" ("competency_id");
--> statement-breakpoint
CREATE TABLE "team_budget" (
  "id" uuid PRIMARY KEY,
  "team_id" uuid NOT NULL,
  "year" integer NOT NULL,
  "allocated_cents" integer NOT NULL CHECK ("allocated_cents" >= 0),
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL,
  UNIQUE ("team_id", "year")
);
