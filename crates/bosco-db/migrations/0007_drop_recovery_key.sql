-- Format v2 wrapped keys bound a recovery public key; v3 code cannot open them, and a key left
-- in place would block its manager from creating a new one. No table holds ciphertexts yet.
DELETE FROM "core"."manager_key" WHERE get_byte("wrapped_key", 0) = 2;--> statement-breakpoint
ALTER TABLE "core"."manager_key" DROP COLUMN "recovery_key";
