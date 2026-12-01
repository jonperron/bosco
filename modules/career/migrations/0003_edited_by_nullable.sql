-- GDPR erasure of a manager (lot 8): the rows they edited stay, with no editor named.
ALTER TABLE "career_path" ALTER COLUMN "edited_by" DROP NOT NULL;
--> statement-breakpoint
ALTER TABLE "career_level" ALTER COLUMN "edited_by" DROP NOT NULL;
--> statement-breakpoint
ALTER TABLE "career_competency" ALTER COLUMN "edited_by" DROP NOT NULL;
--> statement-breakpoint
ALTER TABLE "career_expectation" ALTER COLUMN "edited_by" DROP NOT NULL;
