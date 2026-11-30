-- Unqualified on purpose: the module role's search_path puts every table in module_career.
-- person_id and manager_id are core ids with no foreign key: the module never reads core.
CREATE TABLE "one_on_one" (
  "id" uuid PRIMARY KEY,
  "person_id" uuid NOT NULL,
  "manager_id" uuid NOT NULL,
  "scheduled_at" timestamp with time zone NOT NULL,
  "private_notes" bytea,
  "shared_summary" bytea,
  "archived_at" timestamp with time zone,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE INDEX "one_on_one_person_idx" ON "one_on_one" ("person_id", "scheduled_at");
--> statement-breakpoint
CREATE TABLE "one_on_one_agenda_item" (
  "id" uuid PRIMARY KEY,
  "one_on_one_id" uuid NOT NULL REFERENCES "one_on_one" ("id") ON DELETE CASCADE,
  "position" integer NOT NULL,
  "text" bytea NOT NULL,
  "source" text DEFAULT 'manual' NOT NULL CHECK ("source" IN ('manual', 'plan_builder')),
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE INDEX "one_on_one_agenda_item_parent_idx" ON "one_on_one_agenda_item" ("one_on_one_id");
--> statement-breakpoint
CREATE TABLE "one_on_one_action_item" (
  "id" uuid PRIMARY KEY,
  "one_on_one_id" uuid NOT NULL REFERENCES "one_on_one" ("id") ON DELETE CASCADE,
  "text" bytea NOT NULL,
  "done_at" timestamp with time zone,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
CREATE INDEX "one_on_one_action_item_parent_idx" ON "one_on_one_action_item" ("one_on_one_id");
