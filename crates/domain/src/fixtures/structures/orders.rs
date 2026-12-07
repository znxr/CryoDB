use super::build::{ColumnSeed, IndexFlavor, columns, constraint, foreign_key, index, trigger};
use crate::{
    ConnectionId, ConstraintKind, ReferentialAction, TableKind, TableStats, TableStructure,
    TriggerTiming,
};

const COLUMNS: &[ColumnSeed] = &[
    ColumnSeed::required("id", "int8")
        .with_default("nextval('orders_id_seq'::regclass)")
        .primary_key(),
    ColumnSeed::required("user_id", "int8")
        .references("users", "id")
        .comment("Customer who placed the order."),
    ColumnSeed::required("status", "order_status").with_default("'pending'::order_status"),
    ColumnSeed::required("total", "numeric(12,2)")
        .comment("Order total including tax, in currency units."),
    ColumnSeed::required("currency", "char(3)").with_default("'USD'::bpchar"),
    ColumnSeed::required("items", "int4").with_default("1"),
    ColumnSeed::required("placed_at", "timestamptz").with_default("now()"),
    ColumnSeed::optional("shipped_at", "timestamptz")
        .comment("Set by trg_orders_set_shipped_at when status becomes shipped."),
];

const DDL: &str = "\
CREATE TABLE public.orders (
    id          int8           NOT NULL DEFAULT nextval('orders_id_seq'::regclass),
    user_id     int8           NOT NULL,
    status      order_status   NOT NULL DEFAULT 'pending'::order_status,
    total       numeric(12,2)  NOT NULL,
    currency    char(3)        NOT NULL DEFAULT 'USD'::bpchar,
    items       int4           NOT NULL DEFAULT 1,
    placed_at   timestamptz    NOT NULL DEFAULT now(),
    shipped_at  timestamptz,
    CONSTRAINT orders_pkey PRIMARY KEY (id),
    CONSTRAINT orders_user_id_fkey FOREIGN KEY (user_id)
        REFERENCES public.users (id) ON UPDATE NO ACTION ON DELETE RESTRICT,
    CONSTRAINT orders_total_non_negative CHECK (total >= 0),
    CONSTRAINT orders_items_positive CHECK (items > 0),
    CONSTRAINT orders_currency_iso CHECK (currency ~ '^[A-Z]{3}$')
);

ALTER TABLE public.orders
    ADD CONSTRAINT orders_shipped_after_placed
    CHECK (shipped_at IS NULL OR shipped_at >= placed_at) NOT VALID;

ALTER TABLE public.orders OWNER TO cryo_owner;

COMMENT ON TABLE public.orders IS 'Checkout orders. Totals are stored in the order currency.';
COMMENT ON COLUMN public.orders.user_id IS 'Customer who placed the order.';
COMMENT ON COLUMN public.orders.total IS 'Order total including tax, in currency units.';
COMMENT ON COLUMN public.orders.shipped_at IS 'Set by trg_orders_set_shipped_at when status becomes shipped.';

CREATE INDEX idx_orders_user_id ON public.orders USING btree (user_id);
CREATE INDEX idx_orders_status_placed ON public.orders USING btree (status, placed_at DESC);

CREATE TRIGGER trg_orders_set_shipped_at
    BEFORE UPDATE OF status ON public.orders
    FOR EACH ROW
    WHEN (NEW.status = 'shipped' AND OLD.status IS DISTINCT FROM 'shipped')
    EXECUTE FUNCTION public.set_shipped_at();

CREATE TRIGGER trg_orders_refresh_metrics
    AFTER INSERT OR UPDATE OR DELETE ON public.orders
    FOR EACH STATEMENT EXECUTE FUNCTION public.refresh_metrics();

CREATE TRIGGER trg_orders_audit
    AFTER INSERT OR UPDATE OR DELETE ON public.orders
    FOR EACH ROW EXECUTE FUNCTION audit.log_row_change();";

pub(super) fn structure() -> TableStructure {
    TableStructure {
        connection: ConnectionId(1),
        schema: "public".into(),
        name: "orders".into(),
        kind: TableKind::Table,
        owner: "cryo_owner".into(),
        comment: Some("Checkout orders. Totals are stored in the order currency.".into()),
        columns: columns(COLUMNS),
        indexes: vec![
            index(
                IndexFlavor::Primary,
                "orders_pkey",
                &["id"],
                "btree",
                "3960 kB",
                15_402_118,
            ),
            index(
                IndexFlavor::Plain,
                "idx_orders_user_id",
                &["user_id"],
                "btree",
                "1312 kB",
                2_781_904,
            ),
            index(
                IndexFlavor::Plain,
                "idx_orders_status_placed",
                &["status", "placed_at DESC"],
                "btree",
                "5528 kB",
                20_749,
            ),
        ],
        foreign_keys: vec![foreign_key(
            "orders_user_id_fkey",
            &["user_id"],
            "public.users",
            &["id"],
            ReferentialAction::Restrict,
            ReferentialAction::NoAction,
        )],
        constraints: vec![
            constraint(
                "orders_total_non_negative",
                ConstraintKind::Check,
                "CHECK (total >= 0)",
            ),
            constraint(
                "orders_items_positive",
                ConstraintKind::Check,
                "CHECK (items > 0)",
            ),
            constraint(
                "orders_currency_iso",
                ConstraintKind::Check,
                "CHECK (currency ~ '^[A-Z]{3}$')",
            ),
            constraint(
                "orders_shipped_after_placed",
                ConstraintKind::Check,
                "CHECK (shipped_at IS NULL OR shipped_at >= placed_at) NOT VALID",
            ),
        ],
        triggers: vec![
            trigger(
                "trg_orders_set_shipped_at",
                TriggerTiming::Before,
                &["UPDATE OF status"],
                "public.set_shipped_at()",
                true,
            ),
            trigger(
                "trg_orders_refresh_metrics",
                TriggerTiming::After,
                &["INSERT", "UPDATE", "DELETE"],
                "public.refresh_metrics()",
                true,
            ),
            trigger(
                "trg_orders_audit",
                TriggerTiming::After,
                &["INSERT", "UPDATE", "DELETE"],
                "audit.log_row_change()",
                true,
            ),
        ],
        stats: TableStats {
            rows_estimate: 184_302,
            total_size: "26 MB".into(),
            table_size: "15 MB".into(),
            index_size: "11 MB".into(),
            toast_size: "8192 bytes".into(),
            seq_scans: 9_412,
            index_scans: 18_204_771,
            live_tuples: 184_302,
            dead_tuples: 6_877,
            last_vacuum: "2026-10-23 23:41:07 (autovacuum)".into(),
            last_analyze: "2026-10-24 04:10:52 (autoanalyze)".into(),
        },
        ddl: DDL.into(),
    }
}
