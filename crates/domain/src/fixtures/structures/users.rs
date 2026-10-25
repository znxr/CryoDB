use super::build::{ColumnSeed, IndexFlavor, columns, constraint, index, trigger};
use crate::{ConnectionId, ConstraintKind, TableKind, TableStats, TableStructure, TriggerTiming};

const COLUMNS: &[ColumnSeed] = &[
    ColumnSeed::required("id", "int8")
        .with_default("nextval('users_id_seq'::regclass)")
        .primary_key(),
    ColumnSeed::required("email", "text")
        .unique()
        .comment("Login email, always stored lower-cased."),
    ColumnSeed::required("full_name", "text"),
    ColumnSeed::required("country", "text").comment("ISO 3166-1 alpha-2 country code."),
    ColumnSeed::required("plan", "plan_tier")
        .with_default("'free'::plan_tier")
        .comment("Current subscription tier."),
    ColumnSeed::required("mrr", "numeric(10,2)")
        .with_default("0")
        .comment("Monthly recurring revenue in USD, refreshed by calculate_mrr()."),
    ColumnSeed::required("active", "bool").with_default("true"),
    ColumnSeed::required("created_at", "timestamptz").with_default("now()"),
    ColumnSeed::optional("last_seen_at", "timestamptz")
        .comment("Last authenticated request; NULL if the user never logged in."),
    ColumnSeed::optional("metadata", "jsonb"),
];

const DDL: &str = "\
CREATE TABLE public.users (
    id            int8           NOT NULL DEFAULT nextval('users_id_seq'::regclass),
    email         text           NOT NULL,
    full_name     text           NOT NULL,
    country       text           NOT NULL,
    plan          plan_tier      NOT NULL DEFAULT 'free'::plan_tier,
    mrr           numeric(10,2)  NOT NULL DEFAULT 0,
    active        bool           NOT NULL DEFAULT true,
    created_at    timestamptz    NOT NULL DEFAULT now(),
    last_seen_at  timestamptz,
    metadata      jsonb,
    CONSTRAINT users_pkey PRIMARY KEY (id),
    CONSTRAINT users_email_key UNIQUE (email),
    CONSTRAINT users_email_lowercase CHECK (email = lower(email)),
    CONSTRAINT users_country_iso CHECK (country ~ '^[A-Z]{2}$'),
    CONSTRAINT users_mrr_non_negative CHECK (mrr >= 0)
);

ALTER TABLE public.users OWNER TO cryo_owner;

COMMENT ON TABLE public.users IS 'Customer accounts: one row per workspace owner.';
COMMENT ON COLUMN public.users.email IS 'Login email, always stored lower-cased.';
COMMENT ON COLUMN public.users.country IS 'ISO 3166-1 alpha-2 country code.';
COMMENT ON COLUMN public.users.plan IS 'Current subscription tier.';
COMMENT ON COLUMN public.users.mrr IS 'Monthly recurring revenue in USD, refreshed by calculate_mrr().';
COMMENT ON COLUMN public.users.last_seen_at IS 'Last authenticated request; NULL if the user never logged in.';

CREATE INDEX idx_users_plan_active ON public.users USING btree (plan, active);
CREATE INDEX idx_users_created_at ON public.users USING btree (created_at DESC);
CREATE INDEX idx_users_metadata ON public.users USING gin (metadata jsonb_path_ops);
CREATE INDEX idx_users_last_seen_active ON public.users USING btree (last_seen_at) WHERE active;

CREATE TRIGGER trg_users_normalize_email
    BEFORE INSERT OR UPDATE OF email ON public.users
    FOR EACH ROW EXECUTE FUNCTION public.normalize_email();

CREATE TRIGGER trg_users_sync_mrr
    BEFORE UPDATE OF plan ON public.users
    FOR EACH ROW EXECUTE FUNCTION public.sync_user_mrr();

CREATE TRIGGER trg_users_audit
    AFTER INSERT OR UPDATE OR DELETE ON public.users
    FOR EACH ROW EXECUTE FUNCTION audit.log_row_change();

ALTER TABLE public.users DISABLE TRIGGER trg_users_audit;";

pub(super) fn structure() -> TableStructure {
    TableStructure {
        connection: ConnectionId(1),
        schema: "public".into(),
        name: "users".into(),
        kind: TableKind::Table,
        owner: "cryo_owner".into(),
        comment: Some("Customer accounts: one row per workspace owner.".into()),
        columns: columns(COLUMNS),
        indexes: vec![
            index(
                IndexFlavor::Primary,
                "users_pkey",
                &["id"],
                "btree",
                "280 kB",
                4_812_330,
            ),
            index(
                IndexFlavor::Unique,
                "users_email_key",
                &["email"],
                "btree",
                "640 kB",
                1_204_118,
            ),
            index(
                IndexFlavor::Plain,
                "idx_users_plan_active",
                &["plan", "active"],
                "btree",
                "168 kB",
                38_412,
            ),
            index(
                IndexFlavor::Plain,
                "idx_users_created_at",
                &["created_at DESC"],
                "btree",
                "288 kB",
                9_870,
            ),
            index(
                IndexFlavor::Plain,
                "idx_users_metadata",
                &["metadata jsonb_path_ops"],
                "gin",
                "1104 kB",
                214,
            ),
            index(
                IndexFlavor::Plain,
                "idx_users_last_seen_active",
                &["last_seen_at"],
                "btree",
                "96 kB",
                0,
            ),
        ],
        foreign_keys: Vec::new(),
        constraints: vec![
            constraint("users_email_key", ConstraintKind::Unique, "UNIQUE (email)"),
            constraint(
                "users_email_lowercase",
                ConstraintKind::Check,
                "CHECK (email = lower(email))",
            ),
            constraint(
                "users_country_iso",
                ConstraintKind::Check,
                "CHECK (country ~ '^[A-Z]{2}$')",
            ),
            constraint(
                "users_mrr_non_negative",
                ConstraintKind::Check,
                "CHECK (mrr >= 0)",
            ),
        ],
        triggers: vec![
            trigger(
                "trg_users_normalize_email",
                TriggerTiming::Before,
                &["INSERT", "UPDATE OF email"],
                "public.normalize_email()",
                true,
            ),
            trigger(
                "trg_users_sync_mrr",
                TriggerTiming::Before,
                &["UPDATE OF plan"],
                "public.sync_user_mrr()",
                true,
            ),
            trigger(
                "trg_users_audit",
                TriggerTiming::After,
                &["INSERT", "UPDATE", "DELETE"],
                "audit.log_row_change()",
                false,
            ),
        ],
        stats: TableStats {
            rows_estimate: 12_480,
            total_size: "5944 kB".into(),
            table_size: "3184 kB".into(),
            index_size: "2576 kB".into(),
            toast_size: "184 kB".into(),
            seq_scans: 1_284,
            index_scans: 6_064_944,
            live_tuples: 12_480,
            dead_tuples: 318,
            last_vacuum: "2026-10-24 06:12:41 (autovacuum)".into(),
            last_analyze: "2026-10-24 06:12:44 (autoanalyze)".into(),
        },
        ddl: DDL.into(),
    }
}
