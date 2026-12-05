-- Unqualified on purpose: the module role's search_path puts it in module_budget.
-- team_id and manager_id are core ids; no foreign key, the module cannot see core. manager_id
-- is the team's owner when the row was written, what the manager's erasure deletes by.
-- Amounts in integer cents of the install currency, below 10^12.
CREATE TABLE "allocation" (
  "team_id" uuid NOT NULL,
  "manager_id" uuid NOT NULL,
  "year" integer NOT NULL,
  "line" text NOT NULL,
  "allocated_cents" bigint NOT NULL,
  "updated_at" timestamp with time zone DEFAULT now() NOT NULL,
  PRIMARY KEY ("team_id", "year", "line"),
  CONSTRAINT "allocation_year" CHECK ("year" BETWEEN 2000 AND 2100),
  CONSTRAINT "allocation_line" CHECK ("line" IN ('headcount', 'licences', 'expenses')),
  CONSTRAINT "allocation_cents" CHECK ("allocated_cents" >= 0 AND "allocated_cents" < 1000000000000)
);
--> statement-breakpoint
-- An open position's estimated yearly cost, never a person's salary.
CREATE TABLE "position" (
  "id" uuid PRIMARY KEY,
  "team_id" uuid NOT NULL,
  "manager_id" uuid NOT NULL,
  "title" text NOT NULL,
  "starts_on" date NOT NULL,
  "yearly_cost_cents" bigint NOT NULL,
  "state" text DEFAULT 'open' NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "position_title_length" CHECK (char_length("title") BETWEEN 1 AND 200),
  CONSTRAINT "position_starts_on" CHECK (
    EXTRACT(DAY FROM "starts_on") = 1 AND EXTRACT(YEAR FROM "starts_on") BETWEEN 2000 AND 2100
  ),
  CONSTRAINT "position_cents" CHECK (
    "yearly_cost_cents" >= 0 AND "yearly_cost_cents" < 1000000000000
  ),
  CONSTRAINT "position_state" CHECK ("state" IN ('open', 'filled', 'cancelled'))
);
--> statement-breakpoint
CREATE INDEX "position_team_starts_idx" ON "position" ("team_id", "starts_on");
--> statement-breakpoint
CREATE TABLE "licence" (
  "id" uuid PRIMARY KEY,
  "team_id" uuid NOT NULL,
  "manager_id" uuid NOT NULL,
  "year" integer NOT NULL,
  "name" text NOT NULL,
  "vendor" text DEFAULT '' NOT NULL,
  "seats" integer NOT NULL,
  "unit_cost_cents" bigint NOT NULL,
  "billing" text NOT NULL,
  "renews_on" date,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "licence_year" CHECK ("year" BETWEEN 2000 AND 2100),
  CONSTRAINT "licence_name_length" CHECK (char_length("name") BETWEEN 1 AND 200),
  CONSTRAINT "licence_vendor_length" CHECK (char_length("vendor") <= 200),
  CONSTRAINT "licence_seats" CHECK ("seats" BETWEEN 1 AND 100000),
  CONSTRAINT "licence_cents" CHECK ("unit_cost_cents" >= 0 AND "unit_cost_cents" < 1000000000000),
  CONSTRAINT "licence_billing" CHECK ("billing" IN ('monthly', 'yearly')),
  CONSTRAINT "licence_renews_on" CHECK (
    "renews_on" IS NULL OR EXTRACT(YEAR FROM "renews_on") BETWEEN 2000 AND 2100
  )
);
--> statement-breakpoint
CREATE INDEX "licence_team_year_idx" ON "licence" ("team_id", "year");
--> statement-breakpoint
CREATE INDEX "licence_team_renews_idx" ON "licence" ("team_id", "renews_on");
--> statement-breakpoint
CREATE TABLE "expense" (
  "id" uuid PRIMARY KEY,
  "team_id" uuid NOT NULL,
  "manager_id" uuid NOT NULL,
  "spent_on" date NOT NULL,
  "label" text NOT NULL,
  "category" text DEFAULT '' NOT NULL,
  "amount_cents" bigint NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "expense_spent_on" CHECK (EXTRACT(YEAR FROM "spent_on") BETWEEN 2000 AND 2100),
  CONSTRAINT "expense_label_length" CHECK (char_length("label") BETWEEN 1 AND 200),
  CONSTRAINT "expense_category_length" CHECK (char_length("category") <= 60),
  CONSTRAINT "expense_cents" CHECK ("amount_cents" >= 0 AND "amount_cents" < 1000000000000)
);
--> statement-breakpoint
CREATE INDEX "expense_team_spent_idx" ON "expense" ("team_id", "spent_on");
--> statement-breakpoint
-- The manager's erasure deletes by manager_id.
CREATE INDEX "allocation_manager_idx" ON "allocation" ("manager_id");
--> statement-breakpoint
CREATE INDEX "position_manager_idx" ON "position" ("manager_id");
--> statement-breakpoint
CREATE INDEX "licence_manager_idx" ON "licence" ("manager_id");
--> statement-breakpoint
CREATE INDEX "expense_manager_idx" ON "expense" ("manager_id");
