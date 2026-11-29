CREATE TABLE "core"."manager_key" (
	"manager_person_id" uuid PRIMARY KEY NOT NULL,
	"wrapped_key" "bytea" NOT NULL,
	"recovery_key" "bytea" NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"updated_at" timestamp with time zone DEFAULT now() NOT NULL
);
--> statement-breakpoint
ALTER TABLE "core"."manager_key" ADD CONSTRAINT "manager_key_manager_person_id_person_id_fk" FOREIGN KEY ("manager_person_id") REFERENCES "core"."person"("id") ON DELETE restrict ON UPDATE no action;