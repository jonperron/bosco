-- Hand-written: drizzle-kit cannot express triggers.
-- Refuses a current attachment that closes a cycle (A manages B manages A, at any depth), whoever
-- writes it: the CSV import, a handover or a new person.
CREATE FUNCTION "core"."manager_attachment_refuse_cycle"() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
  -- Ending an attachment only removes an edge.
  IF NEW.ended_at IS NOT NULL THEN
    RETURN NULL;
  END IF;
  -- Writers queue here until commit, so two attachments that together close a cycle cannot both
  -- pass: the query below runs on a fresh snapshot that sees what the previous writer committed.
  -- That holds under READ COMMITTED, the level of every writer but the demo seed (SERIALIZABLE,
  -- and only on an install with no accounts); a stricter writer checks its older snapshot.
  PERFORM pg_advisory_xact_lock(hashtext('bosco.manager_attachment_cycle'));
  IF EXISTS (
    WITH RECURSIVE chain(person_id) AS (
      SELECT NEW.manager_id
      UNION
      SELECT attachment.manager_id
        FROM "core"."manager_attachment" AS attachment
        JOIN chain ON attachment.person_id = chain.person_id
       WHERE attachment.ended_at IS NULL
    )
    SELECT 1 FROM chain WHERE chain.person_id = NEW.person_id
  ) THEN
    RAISE EXCEPTION 'This manager attachment would form a cycle.'
      USING ERRCODE = 'check_violation', CONSTRAINT = 'manager_attachment_no_cycle';
  END IF;
  RETURN NULL;
END
$$;
--> statement-breakpoint
CREATE TRIGGER "manager_attachment_no_cycle"
  AFTER INSERT OR UPDATE ON "core"."manager_attachment"
  FOR EACH ROW EXECUTE FUNCTION "core"."manager_attachment_refuse_cycle"();
