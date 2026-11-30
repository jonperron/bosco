-- Objectives follow the person, not the manager: no manager_id, nothing encrypted.
CREATE TABLE "objective" (
  "id" uuid PRIMARY KEY,
  "person_id" uuid NOT NULL,
  "year" integer NOT NULL CHECK ("year" BETWEEN 2000 AND 2100),
  "title" text NOT NULL,
  "due_on" date,
  "status" text DEFAULT 'on_track' NOT NULL
    CHECK ("status" IN ('on_track', 'at_risk', 'done', 'carried_over')),
  "progress" integer DEFAULT 0 NOT NULL CHECK ("progress" BETWEEN 0 AND 100),
  "set_on" date DEFAULT CURRENT_DATE NOT NULL,
  "closed_on" date,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE INDEX "objective_person_year_idx" ON "objective" ("person_id", "year");
--> statement-breakpoint
CREATE TABLE "objective_key_result" (
  "id" uuid PRIMARY KEY,
  "objective_id" uuid NOT NULL REFERENCES "objective" ("id") ON DELETE CASCADE,
  "position" integer NOT NULL,
  "text" text NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE INDEX "objective_key_result_parent_idx" ON "objective_key_result" ("objective_id");
--> statement-breakpoint
CREATE TABLE "objective_one_on_one" (
  "id" uuid PRIMARY KEY,
  "objective_id" uuid NOT NULL REFERENCES "objective" ("id") ON DELETE CASCADE,
  "one_on_one_id" uuid NOT NULL REFERENCES "one_on_one" ("id") ON DELETE CASCADE,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL,
  UNIQUE ("objective_id", "one_on_one_id")
);
--> statement-breakpoint
CREATE INDEX "objective_one_on_one_one_on_one_idx" ON "objective_one_on_one" ("one_on_one_id");
