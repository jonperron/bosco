ALTER TABLE "core"."account" ADD COLUMN "person_id" uuid;--> statement-breakpoint
ALTER TABLE "core"."team" ADD COLUMN "manager_person_id" uuid;--> statement-breakpoint
ALTER TABLE "core"."account" ADD CONSTRAINT "account_person_id_person_id_fk" FOREIGN KEY ("person_id") REFERENCES "core"."person"("id") ON DELETE restrict ON UPDATE no action;--> statement-breakpoint
ALTER TABLE "core"."team" ADD CONSTRAINT "team_manager_person_id_person_id_fk" FOREIGN KEY ("manager_person_id") REFERENCES "core"."person"("id") ON DELETE restrict ON UPDATE no action;--> statement-breakpoint
CREATE INDEX "manager_attachment_current_manager_index" ON "core"."manager_attachment" USING btree ("manager_id") WHERE "core"."manager_attachment"."ended_at" is null;--> statement-breakpoint
ALTER TABLE "core"."account" ADD CONSTRAINT "account_person_id_unique" UNIQUE("person_id");