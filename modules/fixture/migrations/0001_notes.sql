-- Notes encrypted through the core contract: the GDPR export tests prove a note the exporting
-- manager cannot decrypt is left out.
CREATE TABLE "note" (
  "id" serial PRIMARY KEY,
  "person_id" uuid NOT NULL,
  "purpose" text NOT NULL,
  "ciphertext" bytea NOT NULL
);
