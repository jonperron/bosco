-- Unqualified on purpose: the module role's search_path puts it in the module's schema.
CREATE TABLE "item" ("id" serial PRIMARY KEY, "label" text NOT NULL);
