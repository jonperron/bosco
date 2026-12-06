-- Unqualified on purpose: the module role's search_path puts it in module_feeds.
-- manager_id is a core id; no foreign key, the module cannot see core. Public content, in
-- plaintext: feeds a manager follows and copies of their items.
-- last_error is a fixed code (the fetch error's kind, or not_a_feed), never server text;
-- last_error_status the HTTP status of an http_status error.
-- generation numbers the feed's refresh chain: a queued refresh runs only when its generation
-- is the current one or newer, so a "refresh now" or a pause retires the chain queued before.
CREATE TABLE "feed" (
  "id" uuid PRIMARY KEY,
  "manager_id" uuid NOT NULL,
  "url" text NOT NULL,
  "title" text NOT NULL,
  "etag" text,
  "last_modified" text,
  "last_fetched_at" timestamp with time zone,
  "last_error" text,
  "last_error_status" integer,
  "failures" integer DEFAULT 0 NOT NULL,
  "paused" boolean DEFAULT false NOT NULL,
  "refresh_requested_at" timestamp with time zone,
  "generation" bigint DEFAULT 0 NOT NULL,
  "created_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "feed_manager_url" UNIQUE ("manager_id", "url"),
  CONSTRAINT "feed_url_length" CHECK (char_length("url") BETWEEN 1 AND 2000),
  CONSTRAINT "feed_title_length" CHECK (char_length("title") BETWEEN 1 AND 200)
);
--> statement-breakpoint
-- guid is the entry's id, else its link. summary is plain text, never HTML.
CREATE TABLE "item" (
  "id" uuid PRIMARY KEY,
  "feed_id" uuid NOT NULL REFERENCES "feed" ("id") ON DELETE CASCADE,
  "guid" text NOT NULL,
  "title" text NOT NULL,
  "link" text,
  "published_at" timestamp with time zone,
  "summary" text DEFAULT '' NOT NULL,
  "read_at" timestamp with time zone,
  "fetched_at" timestamp with time zone DEFAULT now() NOT NULL,
  CONSTRAINT "item_feed_guid" UNIQUE ("feed_id", "guid"),
  CONSTRAINT "item_summary_length" CHECK (char_length("summary") <= 2000)
);
--> statement-breakpoint
CREATE INDEX "item_feed_newest_idx" ON "item" ("feed_id", (coalesce("published_at", "fetched_at")) DESC);
--> statement-breakpoint
CREATE INDEX "item_read_idx" ON "item" ("read_at") WHERE "read_at" IS NOT NULL;
