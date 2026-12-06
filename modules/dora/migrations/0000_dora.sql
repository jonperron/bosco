-- Unqualified on purpose: the module role's search_path puts it in module_dora.
-- team_id and manager_id are core ids; no foreign key, the module cannot see core. manager_id
-- is the team's owner when the row was written, what the manager's erasure deletes by.
-- No column names a person: CI posts no author, no title.
-- An ingest token: only its SHA-256 is stored; the token itself is shown once.
CREATE TABLE "ingest_token" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "team_id" uuid NOT NULL,
  "manager_id" uuid NOT NULL,
  "label" text NOT NULL,
  "token_hash" bytea NOT NULL UNIQUE,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  "last_used_at" timestamp with time zone,
  CONSTRAINT "ingest_token_label_length" CHECK (char_length("label") BETWEEN 1 AND 100),
  CONSTRAINT "ingest_token_hash_length" CHECK (octet_length("token_hash") = 32)
);
--> statement-breakpoint
CREATE INDEX "ingest_token_team_idx" ON "ingest_token" ("team_id");
--> statement-breakpoint
CREATE INDEX "ingest_token_manager_idx" ON "ingest_token" ("manager_id");
--> statement-breakpoint
-- A production deployment; outcome failure: the change needed an intervention.
CREATE TABLE "deployment" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "team_id" uuid NOT NULL,
  "manager_id" uuid NOT NULL,
  "external_id" text NOT NULL,
  "service" text NOT NULL,
  "deployed_at" timestamp with time zone NOT NULL,
  "outcome" text NOT NULL,
  "rework" boolean NOT NULL,
  "url" text,
  "received_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "deployment_team_external" UNIQUE ("team_id", "external_id"),
  CONSTRAINT "deployment_external_length" CHECK (char_length("external_id") BETWEEN 1 AND 200),
  CONSTRAINT "deployment_service_length" CHECK (char_length("service") BETWEEN 1 AND 100),
  CONSTRAINT "deployment_outcome" CHECK ("outcome" IN ('success', 'failure')),
  CONSTRAINT "deployment_url" CHECK (
    "url" IS NULL OR (char_length("url") <= 2000 AND "url" LIKE 'https://_%')
  )
);
--> statement-breakpoint
CREATE INDEX "deployment_team_deployed_idx" ON "deployment" ("team_id", "deployed_at");
--> statement-breakpoint
CREATE INDEX "deployment_manager_idx" ON "deployment" ("manager_id");
--> statement-breakpoint
-- A commit a deployment shipped; deleted with its deployment.
CREATE TABLE "change" (
  "deployment_id" uuid NOT NULL REFERENCES "deployment" ("id") ON DELETE CASCADE,
  "sha" text NOT NULL,
  "committed_at" timestamp with time zone NOT NULL,
  PRIMARY KEY ("deployment_id", "sha"),
  CONSTRAINT "change_sha" CHECK ("sha" ~ '^[0-9a-f]{7,64}$')
);
--> statement-breakpoint
CREATE TABLE "incident" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "team_id" uuid NOT NULL,
  "manager_id" uuid NOT NULL,
  "external_id" text NOT NULL,
  "service" text NOT NULL,
  "started_at" timestamp with time zone NOT NULL,
  "resolved_at" timestamp with time zone,
  "url" text,
  "received_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "incident_team_external" UNIQUE ("team_id", "external_id"),
  CONSTRAINT "incident_external_length" CHECK (char_length("external_id") BETWEEN 1 AND 200),
  CONSTRAINT "incident_service_length" CHECK (char_length("service") BETWEEN 1 AND 100),
  CONSTRAINT "incident_resolved" CHECK ("resolved_at" IS NULL OR "resolved_at" >= "started_at"),
  CONSTRAINT "incident_url" CHECK (
    "url" IS NULL OR (char_length("url") <= 2000 AND "url" LIKE 'https://_%')
  )
);
--> statement-breakpoint
CREATE INDEX "incident_team_started_idx" ON "incident" ("team_id", "started_at");
--> statement-breakpoint
CREATE INDEX "incident_team_resolved_idx" ON "incident" ("team_id", "resolved_at");
--> statement-breakpoint
CREATE INDEX "incident_manager_idx" ON "incident" ("manager_id");
