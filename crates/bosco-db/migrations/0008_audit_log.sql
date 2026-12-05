CREATE TABLE "core"."audit_log" (
	"id" uuid PRIMARY KEY DEFAULT gen_random_uuid() NOT NULL,
	"occurred_at" timestamp with time zone DEFAULT now() NOT NULL,
	"actor_person_id" uuid,
	"action" text NOT NULL,
	"subject_person_id" uuid,
	"module" text,
	"purpose" text,
	CONSTRAINT "audit_log_action_known" CHECK ("core"."audit_log"."action" in ('decrypt'))
);
--> statement-breakpoint
CREATE INDEX "audit_log_occurred_at_index" ON "core"."audit_log" USING btree ("occurred_at");