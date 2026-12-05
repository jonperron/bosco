--
-- PostgreSQL database dump
--



SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET transaction_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

--
-- Name: bosco_jobs; Type: SCHEMA; Schema: -; Owner: <app user>
--

CREATE SCHEMA bosco_jobs;


ALTER SCHEMA bosco_jobs OWNER TO <app user>;

--
-- Name: core; Type: SCHEMA; Schema: -; Owner: <app user>
--

CREATE SCHEMA core;


ALTER SCHEMA core OWNER TO <app user>;

--
-- Name: drizzle; Type: SCHEMA; Schema: -; Owner: <app user>
--

CREATE SCHEMA drizzle;


ALTER SCHEMA drizzle OWNER TO <app user>;

--
-- Name: module_career; Type: SCHEMA; Schema: -; Owner: <app user>
--

CREATE SCHEMA module_career;


ALTER SCHEMA module_career OWNER TO <app user>;

--
-- Name: module_example_notes; Type: SCHEMA; Schema: -; Owner: <app user>
--

CREATE SCHEMA module_example_notes;


ALTER SCHEMA module_example_notes OWNER TO <app user>;

--
-- Name: btree_gist; Type: EXTENSION; Schema: -; Owner: -
--

CREATE EXTENSION IF NOT EXISTS btree_gist WITH SCHEMA public;


--
-- Name: EXTENSION btree_gist; Type: COMMENT; Schema: -; Owner: 
--

COMMENT ON EXTENSION btree_gist IS 'support for indexing common datatypes in GiST';


--
-- Name: manager_attachment_refuse_cycle(); Type: FUNCTION; Schema: core; Owner: <app user>
--

CREATE FUNCTION core.manager_attachment_refuse_cycle() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path TO 'pg_catalog', 'pg_temp'
    AS $$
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


ALTER FUNCTION core.manager_attachment_refuse_cycle() OWNER TO <app user>;

SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: job; Type: TABLE; Schema: bosco_jobs; Owner: <app user>
--

CREATE TABLE bosco_jobs.job (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    queue text NOT NULL,
    kind text NOT NULL,
    name text NOT NULL,
    manager_id uuid,
    data jsonb DEFAULT '{}'::jsonb NOT NULL,
    state text DEFAULT 'pending'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    max_attempts integer NOT NULL,
    run_after timestamp with time zone DEFAULT now() NOT NULL,
    locked_until timestamp with time zone,
    last_error text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    finished_at timestamp with time zone,
    CONSTRAINT job_attempts_in_range CHECK (((attempts >= 0) AND (max_attempts >= 1))),
    CONSTRAINT job_kind_known CHECK ((kind = ANY (ARRAY['event'::text, 'job'::text, 'daily'::text]))),
    CONSTRAINT job_state_known CHECK ((state = ANY (ARRAY['pending'::text, 'active'::text, 'done'::text, 'failed'::text])))
);


ALTER TABLE bosco_jobs.job OWNER TO <app user>;

--
-- Name: schedule; Type: TABLE; Schema: bosco_jobs; Owner: <app user>
--

CREATE TABLE bosco_jobs.schedule (
    name text NOT NULL,
    next_run timestamp with time zone NOT NULL
);


ALTER TABLE bosco_jobs.schedule OWNER TO <app user>;

--
-- Name: account; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.account (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    oidc_subject text NOT NULL,
    email text NOT NULL,
    display_name text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    person_id uuid
);


ALTER TABLE core.account OWNER TO <app user>;

--
-- Name: audit_log; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.audit_log (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    occurred_at timestamp with time zone DEFAULT now() NOT NULL,
    actor_person_id uuid,
    action text NOT NULL,
    subject_person_id uuid,
    module text,
    purpose text,
    CONSTRAINT audit_log_action_known CHECK ((action = ANY (ARRAY['decrypt'::text, 'export'::text, 'erase'::text, 'reencrypt'::text, 'discard'::text, 'purge'::text, 'mail'::text])))
);


ALTER TABLE core.audit_log OWNER TO <app user>;

--
-- Name: manager_attachment; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.manager_attachment (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    person_id uuid NOT NULL,
    manager_id uuid NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    ended_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT manager_attachment_not_self CHECK ((person_id <> manager_id)),
    CONSTRAINT manager_attachment_period_order CHECK ((ended_at > started_at))
);


ALTER TABLE core.manager_attachment OWNER TO <app user>;

--
-- Name: manager_key; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.manager_key (
    manager_person_id uuid NOT NULL,
    wrapped_key bytea NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE core.manager_key OWNER TO <app user>;

--
-- Name: master_key_state; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.master_key_state (
    id boolean DEFAULT true NOT NULL,
    fingerprint bytea NOT NULL,
    rotating boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT master_key_state_single_row CHECK (id)
);


ALTER TABLE core.master_key_state OWNER TO <app user>;

--
-- Name: organisation; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.organisation (
    id boolean DEFAULT true NOT NULL,
    name text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT organisation_single_row CHECK (id)
);


ALTER TABLE core.organisation OWNER TO <app user>;

--
-- Name: person; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.person (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    display_name text NOT NULL,
    email text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE core.person OWNER TO <app user>;

--
-- Name: session; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.session (
    token_hash text NOT NULL,
    account_id uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    CONSTRAINT session_expires_after_created CHECK ((expires_at > created_at)),
    CONSTRAINT session_token_hash_format CHECK ((token_hash ~ '^[0-9a-f]{64}$'::text))
);


ALTER TABLE core.session OWNER TO <app user>;

--
-- Name: team; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.team (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    name text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    manager_person_id uuid
);


ALTER TABLE core.team OWNER TO <app user>;

--
-- Name: team_membership; Type: TABLE; Schema: core; Owner: <app user>
--

CREATE TABLE core.team_membership (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    team_id uuid NOT NULL,
    person_id uuid NOT NULL,
    started_at timestamp with time zone DEFAULT now() NOT NULL,
    ended_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT team_membership_period_order CHECK ((ended_at > started_at))
);


ALTER TABLE core.team_membership OWNER TO <app user>;

--
-- Name: __drizzle_migrations; Type: TABLE; Schema: drizzle; Owner: <app user>
--

CREATE TABLE drizzle.__drizzle_migrations (
    id integer NOT NULL,
    hash text NOT NULL,
    created_at bigint
);


ALTER TABLE drizzle.__drizzle_migrations OWNER TO <app user>;

--
-- Name: __drizzle_migrations_id_seq; Type: SEQUENCE; Schema: drizzle; Owner: <app user>
--

CREATE SEQUENCE drizzle.__drizzle_migrations_id_seq
    AS integer
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


ALTER SEQUENCE drizzle.__drizzle_migrations_id_seq OWNER TO <app user>;

--
-- Name: __drizzle_migrations_id_seq; Type: SEQUENCE OWNED BY; Schema: drizzle; Owner: <app user>
--

ALTER SEQUENCE drizzle.__drizzle_migrations_id_seq OWNED BY drizzle.__drizzle_migrations.id;


--
-- Name: __bosco_migrations; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.__bosco_migrations (
    id integer NOT NULL,
    hash text NOT NULL,
    created_at bigint NOT NULL
);


ALTER TABLE module_career.__bosco_migrations OWNER TO bosco_m_<database>_career;

--
-- Name: __bosco_migrations_id_seq; Type: SEQUENCE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE SEQUENCE module_career.__bosco_migrations_id_seq
    AS integer
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


ALTER SEQUENCE module_career.__bosco_migrations_id_seq OWNER TO bosco_m_<database>_career;

--
-- Name: __bosco_migrations_id_seq; Type: SEQUENCE OWNED BY; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER SEQUENCE module_career.__bosco_migrations_id_seq OWNED BY module_career.__bosco_migrations.id;


--
-- Name: assessment; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.assessment (
    id uuid NOT NULL,
    person_id uuid NOT NULL,
    competency_id uuid NOT NULL,
    self_level smallint NOT NULL,
    manager_level smallint NOT NULL,
    assessed_on date NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT assessment_manager_level_check CHECK (((manager_level >= 1) AND (manager_level <= 5))),
    CONSTRAINT assessment_self_level_check CHECK (((self_level >= 1) AND (self_level <= 5)))
);


ALTER TABLE module_career.assessment OWNER TO bosco_m_<database>_career;

--
-- Name: career_competency; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.career_competency (
    id uuid NOT NULL,
    path_id uuid NOT NULL,
    "position" integer NOT NULL,
    name text NOT NULL,
    hint text DEFAULT ''::text NOT NULL,
    edited_by uuid,
    edited_at timestamp with time zone NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE module_career.career_competency OWNER TO bosco_m_<database>_career;

--
-- Name: career_expectation; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.career_expectation (
    id uuid NOT NULL,
    level_id uuid NOT NULL,
    competency_id uuid NOT NULL,
    expected_level smallint NOT NULL,
    description text NOT NULL,
    edited_by uuid,
    edited_at timestamp with time zone NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT career_expectation_expected_level_check CHECK (((expected_level >= 1) AND (expected_level <= 5)))
);


ALTER TABLE module_career.career_expectation OWNER TO bosco_m_<database>_career;

--
-- Name: career_level; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.career_level (
    id uuid NOT NULL,
    path_id uuid NOT NULL,
    "position" integer NOT NULL,
    name text NOT NULL,
    edited_by uuid,
    edited_at timestamp with time zone NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE module_career.career_level OWNER TO bosco_m_<database>_career;

--
-- Name: career_path; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.career_path (
    id uuid NOT NULL,
    name text NOT NULL,
    edited_by uuid,
    edited_at timestamp with time zone NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE module_career.career_path OWNER TO bosco_m_<database>_career;

--
-- Name: career_placement; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.career_placement (
    id uuid NOT NULL,
    person_id uuid NOT NULL,
    path_id uuid NOT NULL,
    current_level_id uuid NOT NULL,
    target_level_id uuid,
    target_date date,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE module_career.career_placement OWNER TO bosco_m_<database>_career;

--
-- Name: objective; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.objective (
    id uuid NOT NULL,
    person_id uuid NOT NULL,
    year integer NOT NULL,
    title text NOT NULL,
    due_on date,
    status text DEFAULT 'on_track'::text NOT NULL,
    progress integer DEFAULT 0 NOT NULL,
    set_on date DEFAULT CURRENT_DATE NOT NULL,
    closed_on date,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT objective_progress_check CHECK (((progress >= 0) AND (progress <= 100))),
    CONSTRAINT objective_status_check CHECK ((status = ANY (ARRAY['on_track'::text, 'at_risk'::text, 'done'::text, 'carried_over'::text]))),
    CONSTRAINT objective_year_check CHECK (((year >= 2000) AND (year <= 2100)))
);


ALTER TABLE module_career.objective OWNER TO bosco_m_<database>_career;

--
-- Name: objective_key_result; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.objective_key_result (
    id uuid NOT NULL,
    objective_id uuid NOT NULL,
    "position" integer NOT NULL,
    text text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE module_career.objective_key_result OWNER TO bosco_m_<database>_career;

--
-- Name: objective_one_on_one; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.objective_one_on_one (
    id uuid NOT NULL,
    objective_id uuid NOT NULL,
    one_on_one_id uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE module_career.objective_one_on_one OWNER TO bosco_m_<database>_career;

--
-- Name: one_on_one; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.one_on_one (
    id uuid NOT NULL,
    person_id uuid NOT NULL,
    manager_id uuid NOT NULL,
    scheduled_at timestamp with time zone NOT NULL,
    private_notes bytea,
    shared_summary bytea,
    archived_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE module_career.one_on_one OWNER TO bosco_m_<database>_career;

--
-- Name: one_on_one_action_item; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.one_on_one_action_item (
    id uuid NOT NULL,
    one_on_one_id uuid NOT NULL,
    text bytea NOT NULL,
    done_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);


ALTER TABLE module_career.one_on_one_action_item OWNER TO bosco_m_<database>_career;

--
-- Name: one_on_one_agenda_item; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.one_on_one_agenda_item (
    id uuid NOT NULL,
    one_on_one_id uuid NOT NULL,
    "position" integer NOT NULL,
    text bytea NOT NULL,
    source text DEFAULT 'manual'::text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT one_on_one_agenda_item_source_check CHECK ((source = ANY (ARRAY['manual'::text, 'plan_builder'::text])))
);


ALTER TABLE module_career.one_on_one_agenda_item OWNER TO bosco_m_<database>_career;

--
-- Name: skill_to_grow; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.skill_to_grow (
    id uuid NOT NULL,
    person_id uuid NOT NULL,
    competency_id uuid NOT NULL,
    now_level smallint NOT NULL,
    target_level smallint NOT NULL,
    draft boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT skill_to_grow_now_level_check CHECK (((now_level >= 1) AND (now_level <= 5))),
    CONSTRAINT skill_to_grow_target_level_check CHECK (((target_level >= 1) AND (target_level <= 5)))
);


ALTER TABLE module_career.skill_to_grow OWNER TO bosco_m_<database>_career;

--
-- Name: team_budget; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.team_budget (
    id uuid NOT NULL,
    team_id uuid NOT NULL,
    year integer NOT NULL,
    allocated_cents integer NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT team_budget_allocated_cents_check CHECK ((allocated_cents >= 0))
);


ALTER TABLE module_career.team_budget OWNER TO bosco_m_<database>_career;

--
-- Name: training_item; Type: TABLE; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE TABLE module_career.training_item (
    id uuid NOT NULL,
    person_id uuid NOT NULL,
    year integer NOT NULL,
    title text NOT NULL,
    type text NOT NULL,
    competency_id uuid,
    when_text text DEFAULT ''::text NOT NULL,
    cost_cents integer,
    budget_team_id uuid,
    status text NOT NULL,
    draft boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT training_item_check CHECK (((cost_cents IS NULL) OR (budget_team_id IS NOT NULL))),
    CONSTRAINT training_item_cost_cents_check CHECK ((cost_cents >= 0)),
    CONSTRAINT training_item_status_check CHECK ((status = ANY (ARRAY['planned'::text, 'in_progress'::text, 'done'::text]))),
    CONSTRAINT training_item_type_check CHECK ((type = ANY (ARRAY['course'::text, 'conference'::text, 'mentoring'::text, 'on_the_job'::text])))
);


ALTER TABLE module_career.training_item OWNER TO bosco_m_<database>_career;

--
-- Name: __bosco_migrations; Type: TABLE; Schema: module_example_notes; Owner: bosco_m_<database>_example_notes
--

CREATE TABLE module_example_notes.__bosco_migrations (
    id integer NOT NULL,
    hash text NOT NULL,
    created_at bigint NOT NULL
);


ALTER TABLE module_example_notes.__bosco_migrations OWNER TO bosco_m_<database>_example_notes;

--
-- Name: __bosco_migrations_id_seq; Type: SEQUENCE; Schema: module_example_notes; Owner: bosco_m_<database>_example_notes
--

CREATE SEQUENCE module_example_notes.__bosco_migrations_id_seq
    AS integer
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


ALTER SEQUENCE module_example_notes.__bosco_migrations_id_seq OWNER TO bosco_m_<database>_example_notes;

--
-- Name: __bosco_migrations_id_seq; Type: SEQUENCE OWNED BY; Schema: module_example_notes; Owner: bosco_m_<database>_example_notes
--

ALTER SEQUENCE module_example_notes.__bosco_migrations_id_seq OWNED BY module_example_notes.__bosco_migrations.id;


--
-- Name: note; Type: TABLE; Schema: module_example_notes; Owner: bosco_m_<database>_example_notes
--

CREATE TABLE module_example_notes.note (
    id uuid NOT NULL,
    person_id uuid NOT NULL,
    author_manager_id uuid NOT NULL,
    ciphertext bytea NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    archived_at timestamp with time zone
);


ALTER TABLE module_example_notes.note OWNER TO bosco_m_<database>_example_notes;

--
-- Name: __drizzle_migrations id; Type: DEFAULT; Schema: drizzle; Owner: <app user>
--

ALTER TABLE ONLY drizzle.__drizzle_migrations ALTER COLUMN id SET DEFAULT nextval('drizzle.__drizzle_migrations_id_seq'::regclass);


--
-- Name: __bosco_migrations id; Type: DEFAULT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.__bosco_migrations ALTER COLUMN id SET DEFAULT nextval('module_career.__bosco_migrations_id_seq'::regclass);


--
-- Name: __bosco_migrations id; Type: DEFAULT; Schema: module_example_notes; Owner: bosco_m_<database>_example_notes
--

ALTER TABLE ONLY module_example_notes.__bosco_migrations ALTER COLUMN id SET DEFAULT nextval('module_example_notes.__bosco_migrations_id_seq'::regclass);


--
-- Name: job job_pkey; Type: CONSTRAINT; Schema: bosco_jobs; Owner: <app user>
--

ALTER TABLE ONLY bosco_jobs.job
    ADD CONSTRAINT job_pkey PRIMARY KEY (id);


--
-- Name: schedule schedule_pkey; Type: CONSTRAINT; Schema: bosco_jobs; Owner: <app user>
--

ALTER TABLE ONLY bosco_jobs.schedule
    ADD CONSTRAINT schedule_pkey PRIMARY KEY (name);


--
-- Name: account account_oidc_subject_unique; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.account
    ADD CONSTRAINT account_oidc_subject_unique UNIQUE (oidc_subject);


--
-- Name: account account_person_id_unique; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.account
    ADD CONSTRAINT account_person_id_unique UNIQUE (person_id);


--
-- Name: account account_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.account
    ADD CONSTRAINT account_pkey PRIMARY KEY (id);


--
-- Name: audit_log audit_log_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.audit_log
    ADD CONSTRAINT audit_log_pkey PRIMARY KEY (id);


--
-- Name: manager_attachment manager_attachment_no_overlap; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.manager_attachment
    ADD CONSTRAINT manager_attachment_no_overlap EXCLUDE USING gist (person_id WITH =, tstzrange(started_at, ended_at) WITH &&);


--
-- Name: manager_attachment manager_attachment_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.manager_attachment
    ADD CONSTRAINT manager_attachment_pkey PRIMARY KEY (id);


--
-- Name: manager_key manager_key_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.manager_key
    ADD CONSTRAINT manager_key_pkey PRIMARY KEY (manager_person_id);


--
-- Name: master_key_state master_key_state_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.master_key_state
    ADD CONSTRAINT master_key_state_pkey PRIMARY KEY (id);


--
-- Name: organisation organisation_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.organisation
    ADD CONSTRAINT organisation_pkey PRIMARY KEY (id);


--
-- Name: person person_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.person
    ADD CONSTRAINT person_pkey PRIMARY KEY (id);


--
-- Name: session session_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.session
    ADD CONSTRAINT session_pkey PRIMARY KEY (token_hash);


--
-- Name: team_membership team_membership_no_overlap; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.team_membership
    ADD CONSTRAINT team_membership_no_overlap EXCLUDE USING gist (team_id WITH =, person_id WITH =, tstzrange(started_at, ended_at) WITH &&);


--
-- Name: team_membership team_membership_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.team_membership
    ADD CONSTRAINT team_membership_pkey PRIMARY KEY (id);


--
-- Name: team team_pkey; Type: CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.team
    ADD CONSTRAINT team_pkey PRIMARY KEY (id);


--
-- Name: __drizzle_migrations __drizzle_migrations_pkey; Type: CONSTRAINT; Schema: drizzle; Owner: <app user>
--

ALTER TABLE ONLY drizzle.__drizzle_migrations
    ADD CONSTRAINT __drizzle_migrations_pkey PRIMARY KEY (id);


--
-- Name: __bosco_migrations __bosco_migrations_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.__bosco_migrations
    ADD CONSTRAINT __bosco_migrations_pkey PRIMARY KEY (id);


--
-- Name: assessment assessment_person_id_competency_id_key; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.assessment
    ADD CONSTRAINT assessment_person_id_competency_id_key UNIQUE (person_id, competency_id);


--
-- Name: assessment assessment_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.assessment
    ADD CONSTRAINT assessment_pkey PRIMARY KEY (id);


--
-- Name: career_competency career_competency_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_competency
    ADD CONSTRAINT career_competency_pkey PRIMARY KEY (id);


--
-- Name: career_expectation career_expectation_level_id_competency_id_key; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_expectation
    ADD CONSTRAINT career_expectation_level_id_competency_id_key UNIQUE (level_id, competency_id);


--
-- Name: career_expectation career_expectation_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_expectation
    ADD CONSTRAINT career_expectation_pkey PRIMARY KEY (id);


--
-- Name: career_level career_level_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_level
    ADD CONSTRAINT career_level_pkey PRIMARY KEY (id);


--
-- Name: career_path career_path_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_path
    ADD CONSTRAINT career_path_pkey PRIMARY KEY (id);


--
-- Name: career_placement career_placement_person_id_key; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_placement
    ADD CONSTRAINT career_placement_person_id_key UNIQUE (person_id);


--
-- Name: career_placement career_placement_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_placement
    ADD CONSTRAINT career_placement_pkey PRIMARY KEY (id);


--
-- Name: objective_key_result objective_key_result_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.objective_key_result
    ADD CONSTRAINT objective_key_result_pkey PRIMARY KEY (id);


--
-- Name: objective_one_on_one objective_one_on_one_objective_id_one_on_one_id_key; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.objective_one_on_one
    ADD CONSTRAINT objective_one_on_one_objective_id_one_on_one_id_key UNIQUE (objective_id, one_on_one_id);


--
-- Name: objective_one_on_one objective_one_on_one_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.objective_one_on_one
    ADD CONSTRAINT objective_one_on_one_pkey PRIMARY KEY (id);


--
-- Name: objective objective_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.objective
    ADD CONSTRAINT objective_pkey PRIMARY KEY (id);


--
-- Name: one_on_one_action_item one_on_one_action_item_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.one_on_one_action_item
    ADD CONSTRAINT one_on_one_action_item_pkey PRIMARY KEY (id);


--
-- Name: one_on_one_agenda_item one_on_one_agenda_item_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.one_on_one_agenda_item
    ADD CONSTRAINT one_on_one_agenda_item_pkey PRIMARY KEY (id);


--
-- Name: one_on_one one_on_one_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.one_on_one
    ADD CONSTRAINT one_on_one_pkey PRIMARY KEY (id);


--
-- Name: skill_to_grow skill_to_grow_person_id_competency_id_key; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.skill_to_grow
    ADD CONSTRAINT skill_to_grow_person_id_competency_id_key UNIQUE (person_id, competency_id);


--
-- Name: skill_to_grow skill_to_grow_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.skill_to_grow
    ADD CONSTRAINT skill_to_grow_pkey PRIMARY KEY (id);


--
-- Name: team_budget team_budget_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.team_budget
    ADD CONSTRAINT team_budget_pkey PRIMARY KEY (id);


--
-- Name: team_budget team_budget_team_id_year_key; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.team_budget
    ADD CONSTRAINT team_budget_team_id_year_key UNIQUE (team_id, year);


--
-- Name: training_item training_item_pkey; Type: CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.training_item
    ADD CONSTRAINT training_item_pkey PRIMARY KEY (id);


--
-- Name: __bosco_migrations __bosco_migrations_pkey; Type: CONSTRAINT; Schema: module_example_notes; Owner: bosco_m_<database>_example_notes
--

ALTER TABLE ONLY module_example_notes.__bosco_migrations
    ADD CONSTRAINT __bosco_migrations_pkey PRIMARY KEY (id);


--
-- Name: note note_pkey; Type: CONSTRAINT; Schema: module_example_notes; Owner: bosco_m_<database>_example_notes
--

ALTER TABLE ONLY module_example_notes.note
    ADD CONSTRAINT note_pkey PRIMARY KEY (id);


--
-- Name: job_claim; Type: INDEX; Schema: bosco_jobs; Owner: <app user>
--

CREATE INDEX job_claim ON bosco_jobs.job USING btree (queue, run_after) WHERE (state = 'pending'::text);


--
-- Name: account_email_lower_unique; Type: INDEX; Schema: core; Owner: <app user>
--

CREATE UNIQUE INDEX account_email_lower_unique ON core.account USING btree (lower(email));


--
-- Name: audit_log_occurred_at_index; Type: INDEX; Schema: core; Owner: <app user>
--

CREATE INDEX audit_log_occurred_at_index ON core.audit_log USING btree (occurred_at);


--
-- Name: manager_attachment_current_manager_index; Type: INDEX; Schema: core; Owner: <app user>
--

CREATE INDEX manager_attachment_current_manager_index ON core.manager_attachment USING btree (manager_id) WHERE (ended_at IS NULL);


--
-- Name: person_email_lower_unique; Type: INDEX; Schema: core; Owner: <app user>
--

CREATE UNIQUE INDEX person_email_lower_unique ON core.person USING btree (lower(email));


--
-- Name: session_account_id_index; Type: INDEX; Schema: core; Owner: <app user>
--

CREATE INDEX session_account_id_index ON core.session USING btree (account_id);


--
-- Name: session_expires_at_index; Type: INDEX; Schema: core; Owner: <app user>
--

CREATE INDEX session_expires_at_index ON core.session USING btree (expires_at);


--
-- Name: assessment_competency_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX assessment_competency_idx ON module_career.assessment USING btree (competency_id);


--
-- Name: career_competency_path_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX career_competency_path_idx ON module_career.career_competency USING btree (path_id, "position");


--
-- Name: career_expectation_competency_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX career_expectation_competency_idx ON module_career.career_expectation USING btree (competency_id);


--
-- Name: career_level_path_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX career_level_path_idx ON module_career.career_level USING btree (path_id, "position");


--
-- Name: objective_key_result_parent_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX objective_key_result_parent_idx ON module_career.objective_key_result USING btree (objective_id);


--
-- Name: objective_one_on_one_one_on_one_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX objective_one_on_one_one_on_one_idx ON module_career.objective_one_on_one USING btree (one_on_one_id);


--
-- Name: objective_person_year_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX objective_person_year_idx ON module_career.objective USING btree (person_id, year);


--
-- Name: one_on_one_action_item_parent_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX one_on_one_action_item_parent_idx ON module_career.one_on_one_action_item USING btree (one_on_one_id);


--
-- Name: one_on_one_agenda_item_parent_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX one_on_one_agenda_item_parent_idx ON module_career.one_on_one_agenda_item USING btree (one_on_one_id);


--
-- Name: one_on_one_person_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX one_on_one_person_idx ON module_career.one_on_one USING btree (person_id, scheduled_at);


--
-- Name: skill_to_grow_competency_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX skill_to_grow_competency_idx ON module_career.skill_to_grow USING btree (competency_id);


--
-- Name: training_item_budget_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX training_item_budget_idx ON module_career.training_item USING btree (budget_team_id, year);


--
-- Name: training_item_competency_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX training_item_competency_idx ON module_career.training_item USING btree (competency_id);


--
-- Name: training_item_person_idx; Type: INDEX; Schema: module_career; Owner: bosco_m_<database>_career
--

CREATE INDEX training_item_person_idx ON module_career.training_item USING btree (person_id, year);


--
-- Name: note_person_idx; Type: INDEX; Schema: module_example_notes; Owner: bosco_m_<database>_example_notes
--

CREATE INDEX note_person_idx ON module_example_notes.note USING btree (person_id, created_at);


--
-- Name: manager_attachment manager_attachment_no_cycle; Type: TRIGGER; Schema: core; Owner: <app user>
--

CREATE TRIGGER manager_attachment_no_cycle AFTER INSERT OR UPDATE ON core.manager_attachment FOR EACH ROW EXECUTE FUNCTION core.manager_attachment_refuse_cycle();


--
-- Name: account account_person_id_person_id_fk; Type: FK CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.account
    ADD CONSTRAINT account_person_id_person_id_fk FOREIGN KEY (person_id) REFERENCES core.person(id) ON DELETE RESTRICT;


--
-- Name: manager_attachment manager_attachment_manager_id_person_id_fk; Type: FK CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.manager_attachment
    ADD CONSTRAINT manager_attachment_manager_id_person_id_fk FOREIGN KEY (manager_id) REFERENCES core.person(id) ON DELETE RESTRICT;


--
-- Name: manager_attachment manager_attachment_person_id_person_id_fk; Type: FK CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.manager_attachment
    ADD CONSTRAINT manager_attachment_person_id_person_id_fk FOREIGN KEY (person_id) REFERENCES core.person(id) ON DELETE RESTRICT;


--
-- Name: manager_key manager_key_manager_person_id_person_id_fk; Type: FK CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.manager_key
    ADD CONSTRAINT manager_key_manager_person_id_person_id_fk FOREIGN KEY (manager_person_id) REFERENCES core.person(id) ON DELETE RESTRICT;


--
-- Name: session session_account_id_account_id_fk; Type: FK CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.session
    ADD CONSTRAINT session_account_id_account_id_fk FOREIGN KEY (account_id) REFERENCES core.account(id) ON DELETE CASCADE;


--
-- Name: team team_manager_person_id_person_id_fk; Type: FK CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.team
    ADD CONSTRAINT team_manager_person_id_person_id_fk FOREIGN KEY (manager_person_id) REFERENCES core.person(id) ON DELETE RESTRICT;


--
-- Name: team_membership team_membership_person_id_person_id_fk; Type: FK CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.team_membership
    ADD CONSTRAINT team_membership_person_id_person_id_fk FOREIGN KEY (person_id) REFERENCES core.person(id) ON DELETE RESTRICT;


--
-- Name: team_membership team_membership_team_id_team_id_fk; Type: FK CONSTRAINT; Schema: core; Owner: <app user>
--

ALTER TABLE ONLY core.team_membership
    ADD CONSTRAINT team_membership_team_id_team_id_fk FOREIGN KEY (team_id) REFERENCES core.team(id) ON DELETE RESTRICT;


--
-- Name: assessment assessment_competency_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.assessment
    ADD CONSTRAINT assessment_competency_id_fkey FOREIGN KEY (competency_id) REFERENCES module_career.career_competency(id);


--
-- Name: career_competency career_competency_path_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_competency
    ADD CONSTRAINT career_competency_path_id_fkey FOREIGN KEY (path_id) REFERENCES module_career.career_path(id) ON DELETE CASCADE;


--
-- Name: career_expectation career_expectation_competency_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_expectation
    ADD CONSTRAINT career_expectation_competency_id_fkey FOREIGN KEY (competency_id) REFERENCES module_career.career_competency(id) ON DELETE CASCADE;


--
-- Name: career_expectation career_expectation_level_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_expectation
    ADD CONSTRAINT career_expectation_level_id_fkey FOREIGN KEY (level_id) REFERENCES module_career.career_level(id) ON DELETE CASCADE;


--
-- Name: career_level career_level_path_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_level
    ADD CONSTRAINT career_level_path_id_fkey FOREIGN KEY (path_id) REFERENCES module_career.career_path(id) ON DELETE CASCADE;


--
-- Name: career_placement career_placement_current_level_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_placement
    ADD CONSTRAINT career_placement_current_level_id_fkey FOREIGN KEY (current_level_id) REFERENCES module_career.career_level(id);


--
-- Name: career_placement career_placement_path_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_placement
    ADD CONSTRAINT career_placement_path_id_fkey FOREIGN KEY (path_id) REFERENCES module_career.career_path(id);


--
-- Name: career_placement career_placement_target_level_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.career_placement
    ADD CONSTRAINT career_placement_target_level_id_fkey FOREIGN KEY (target_level_id) REFERENCES module_career.career_level(id);


--
-- Name: objective_key_result objective_key_result_objective_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.objective_key_result
    ADD CONSTRAINT objective_key_result_objective_id_fkey FOREIGN KEY (objective_id) REFERENCES module_career.objective(id) ON DELETE CASCADE;


--
-- Name: objective_one_on_one objective_one_on_one_objective_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.objective_one_on_one
    ADD CONSTRAINT objective_one_on_one_objective_id_fkey FOREIGN KEY (objective_id) REFERENCES module_career.objective(id) ON DELETE CASCADE;


--
-- Name: objective_one_on_one objective_one_on_one_one_on_one_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.objective_one_on_one
    ADD CONSTRAINT objective_one_on_one_one_on_one_id_fkey FOREIGN KEY (one_on_one_id) REFERENCES module_career.one_on_one(id) ON DELETE CASCADE;


--
-- Name: one_on_one_action_item one_on_one_action_item_one_on_one_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.one_on_one_action_item
    ADD CONSTRAINT one_on_one_action_item_one_on_one_id_fkey FOREIGN KEY (one_on_one_id) REFERENCES module_career.one_on_one(id) ON DELETE CASCADE;


--
-- Name: one_on_one_agenda_item one_on_one_agenda_item_one_on_one_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.one_on_one_agenda_item
    ADD CONSTRAINT one_on_one_agenda_item_one_on_one_id_fkey FOREIGN KEY (one_on_one_id) REFERENCES module_career.one_on_one(id) ON DELETE CASCADE;


--
-- Name: skill_to_grow skill_to_grow_competency_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.skill_to_grow
    ADD CONSTRAINT skill_to_grow_competency_id_fkey FOREIGN KEY (competency_id) REFERENCES module_career.career_competency(id);


--
-- Name: training_item training_item_competency_id_fkey; Type: FK CONSTRAINT; Schema: module_career; Owner: bosco_m_<database>_career
--

ALTER TABLE ONLY module_career.training_item
    ADD CONSTRAINT training_item_competency_id_fkey FOREIGN KEY (competency_id) REFERENCES module_career.career_competency(id);


--
-- Name: SCHEMA module_career; Type: ACL; Schema: -; Owner: <app user>
--

GRANT ALL ON SCHEMA module_career TO bosco_m_<database>_career;


--
-- Name: SCHEMA module_example_notes; Type: ACL; Schema: -; Owner: <app user>
--

GRANT ALL ON SCHEMA module_example_notes TO bosco_m_<database>_example_notes;


--
-- PostgreSQL database dump complete
--
