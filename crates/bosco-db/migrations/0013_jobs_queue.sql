CREATE SCHEMA "bosco_jobs";
--> statement-breakpoint
CREATE TABLE "bosco_jobs"."job" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"queue" text NOT NULL,
	"kind" text NOT NULL,
	"name" text NOT NULL,
	"manager_id" uuid,
	"data" jsonb DEFAULT '{}'::jsonb NOT NULL,
	"state" text DEFAULT 'pending' NOT NULL,
	"attempts" integer DEFAULT 0 NOT NULL,
	"max_attempts" integer NOT NULL,
	"run_after" timestamp with time zone DEFAULT now() NOT NULL,
	"locked_until" timestamp with time zone,
	"last_error" text,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"finished_at" timestamp with time zone,
	CONSTRAINT "job_kind_known" CHECK ("bosco_jobs"."job"."kind" in ('event', 'job', 'daily')),
	CONSTRAINT "job_state_known" CHECK ("bosco_jobs"."job"."state" in ('pending', 'active', 'done', 'failed')),
	CONSTRAINT "job_attempts_in_range" CHECK ("bosco_jobs"."job"."attempts" >= 0 and "bosco_jobs"."job"."max_attempts" >= 1)
);
--> statement-breakpoint
CREATE TABLE "bosco_jobs"."schedule" (
	"name" text PRIMARY KEY NOT NULL,
	"next_run" timestamp with time zone NOT NULL
);
--> statement-breakpoint
CREATE INDEX "job_claim" ON "bosco_jobs"."job" USING btree ("queue","run_after") WHERE "bosco_jobs"."job"."state" = 'pending';