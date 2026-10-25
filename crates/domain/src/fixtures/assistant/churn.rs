use super::build::{assistant, code, json_string, table, text, thinking, tool_call, user};
use crate::{ConnectionId, Conversation, ToolOutput, ToolStatus, fixtures::CHURN_BY_PLAN};

const DESCRIBE_ORDERS: &str = "\
8 columns · 184,302 rows (estimate)

id          int8           PK
user_id     int8           FK → users.id
status      order_status   pending | paid | shipped | refunded | cancelled
total       numeric(12,2)
currency    char(3)
items       int4
placed_at   timestamptz
shipped_at  timestamptz    nullable

Indexes: orders_pkey (id), idx_orders_user_id (user_id), idx_orders_status_placed (status, placed_at DESC)";

const CHURN_PLAN: &str = "\
Sort  (cost=9874.21..9874.23 rows=8 width=88) (actual time=1838.902..1838.905 rows=8 loops=1)
  Sort Key: (round(((100.0 * (count(*) FILTER (WHERE ...))::numeric) / (count(*))::numeric), 1)) DESC
  ->  HashAggregate  (cost=9873.81..9874.09 rows=8 width=88) (actual time=1838.611..1838.640 rows=8 loops=1)
        Group Key: u.plan, CASE WHEN (u.created_at >= (now() - '3 mons'::interval)) THEN '< 3 months'::text ELSE '3-6 months'::text END
        ->  Hash Right Join  (cost=6120.44..9721.06 rows=6110 width=29) (actual time=1702.118..1831.774 rows=8624 loops=1)
              Hash Cond: (o.user_id = u.id)
              ->  HashAggregate  (cost=5634.02..5788.40 rows=12348 width=24) (actual time=1694.502..1712.093 rows=11204 loops=1)
                    Group Key: o.user_id
                    ->  Seq Scan on orders o  (cost=0.00..4821.78 rows=108298 width=16) (actual time=0.021..1601.338 rows=108412 loops=1)
                          Filter: (status = 'paid'::order_status)
                          Rows Removed by Filter: 75890
                          Buffers: shared hit=212 read=3109
              ->  Hash  (cost=410.20..410.20 rows=6110 width=29) (actual time=6.904..6.905 rows=8624 loops=1)
                    ->  Index Scan using idx_users_created_at on users u  (cost=0.29..410.20 rows=6110 width=29) (actual time=0.019..4.871 rows=8624 loops=1)
                          Index Cond: (created_at >= (now() - '6 mons'::interval))
Planning Time: 0.412 ms
Execution Time: 1842.117 ms";

const CREATE_INDEX: &str = "\
CREATE INDEX CONCURRENTLY idx_orders_user_paid_placed
    ON public.orders USING btree (user_id, placed_at DESC)
    WHERE status = 'paid';";

const ANSWER: &str = "\
**Starter churns the most, and almost all of it happens in the first 90 days.**

- **Starter, < 3 months: 25.9%** (312 of 1,204 accounts), nearly 3x the pro rate at the same tenure.
- **Starter, 3-6 months: 14.3%**. Accounts that survive the first quarter settle down, but still churn 3x more than pro.
- **Free: 10.5-12.0%**. This is inactivity rather than lost revenue, since free accounts carry no MRR.
- **Pro: 9.6% → 4.6%** as tenure grows.
- **Enterprise barely churns**: 3 of 214 accounts.

**Why:** starter accounts in their first 3 months average only **1.2 paid orders**, against 2.6 for starters past month 3 and 5.8 for tenured pro accounts. Accounts that never reach a second paid order are the ones that leave, which points at onboarding and the second purchase rather than at pricing.

Here is the query so you can save it or adjust the `60 days` window:";

const SPEED_UP: &str = "\
Almost all of the time goes into a **sequential scan of `orders`**: 1.6 s of the 1.84 s total. Postgres reads all 184k rows and discards the 75,890 that are not paid before it can find each user's last paid order.

A partial index on `(user_id, placed_at)` that only covers paid orders lets the `last_paid` aggregate read just the rows it needs:

- Estimated runtime drops from **1,842 ms to about 90 ms**.
- The index adds roughly **3.8 MB** and is built `CONCURRENTLY`, so writes to `orders` are never blocked.";

pub(super) fn conversation() -> Conversation {
    let connection = "\"connection\": \"Production · Core\"";
    let churn_sql = json_string(CHURN_BY_PLAN);

    Conversation {
        id: 1,
        title: "Which plans churn the most?".into(),
        updated: "2m ago".into(),
        connection: Some(ConnectionId(1)),
        messages: vec![
            user(
                1,
                "09:31",
                "Which plans churn the most, and why? Use the last 6 months on Production · Core.",
            ),
            assistant(
                2,
                "09:31",
                vec![
                    thinking(
                        "Churn needs a plan dimension and an activity signal. users has plan, active and created_at; orders should give the last paid purchase per user. I'll confirm the schema first, then count an account as churned when it is inactive or has no paid order in the last 60 days, split by plan and by tenure so early churn stands out.",
                    ),
                    text("I'll start by checking which tables hold plans and purchase activity."),
                    tool_call(
                        1,
                        "list_tables",
                        "List tables in public",
                        &format!("{{\n  {connection},\n  \"schema\": \"public\"\n}}"),
                        ToolStatus::Succeeded,
                        Some(34),
                        Some(table(
                            &["table", "rows", "size"],
                            &[
                                &["users", "12.4k", "5944 kB"],
                                &["orders", "184k", "26 MB"],
                                &["order_items", "612k", "58 MB"],
                                &["products", "2.1k", "416 kB"],
                                &["invoices", "96k", "11 MB"],
                                &["sessions", "1.3M", "142 MB"],
                            ],
                        )),
                    ),
                    tool_call(
                        2,
                        "describe_table",
                        "Describe public.users",
                        &format!("{{\n  {connection},\n  \"table\": \"public.users\"\n}}"),
                        ToolStatus::Succeeded,
                        Some(21),
                        Some(table(
                            &["column", "type", "nullable", "default"],
                            &[
                                &["id", "int8", "NO", "nextval('users_id_seq'::regclass)"],
                                &["email", "text", "NO", ""],
                                &["full_name", "text", "NO", ""],
                                &["country", "text", "NO", ""],
                                &["plan", "plan_tier", "NO", "'free'::plan_tier"],
                                &["mrr", "numeric(10,2)", "NO", "0"],
                                &["active", "bool", "NO", "true"],
                                &["created_at", "timestamptz", "NO", "now()"],
                                &["last_seen_at", "timestamptz", "YES", ""],
                                &["metadata", "jsonb", "YES", ""],
                            ],
                        )),
                    ),
                    tool_call(
                        3,
                        "describe_table",
                        "Describe public.orders",
                        &format!("{{\n  {connection},\n  \"table\": \"public.orders\"\n}}"),
                        ToolStatus::Succeeded,
                        Some(19),
                        Some(ToolOutput::Text(DESCRIBE_ORDERS.into())),
                    ),
                    text(
                        "`orders.user_id` references `users.id`, so I can join every account to its last paid order. Running the churn query in a read-only transaction.",
                    ),
                    tool_call(
                        4,
                        "run_query",
                        "Churn by plan and tenure",
                        &format!(
                            "{{\n  {connection},\n  \"read_only\": true,\n  \"max_rows\": 100,\n  \"sql\": {churn_sql}\n}}"
                        ),
                        ToolStatus::Succeeded,
                        Some(1_842),
                        Some(table(
                            &[
                                "plan",
                                "tenure",
                                "customers",
                                "churned",
                                "churn_pct",
                                "avg_paid_orders",
                            ],
                            &[
                                &["starter", "< 3 months", "1204", "312", "25.9", "1.2"],
                                &["starter", "3-6 months", "988", "141", "14.3", "2.6"],
                                &["free", "< 3 months", "2410", "289", "12.0", "0.4"],
                                &["free", "3-6 months", "1876", "197", "10.5", "0.7"],
                                &["pro", "< 3 months", "802", "77", "9.6", "2.9"],
                                &["pro", "3-6 months", "1130", "52", "4.6", "5.8"],
                                &["enterprise", "< 3 months", "38", "1", "2.6", "7.4"],
                                &["enterprise", "3-6 months", "176", "2", "1.1", "11.9"],
                            ],
                        )),
                    ),
                    text(ANSWER),
                    code("sql", CHURN_BY_PLAN),
                ],
            ),
            user(
                3,
                "09:34",
                "That took almost 2 seconds. Can you make it faster?",
            ),
            assistant(
                4,
                "09:34",
                vec![
                    thinking(
                        "1.8 s for about 8.6k users is far too slow. The last_paid CTE aggregates every paid order, so I expect a sequential scan on orders. EXPLAIN ANALYZE will confirm it; if so, a partial index on (user_id, placed_at) restricted to paid orders lets Postgres read only the rows it needs.",
                    ),
                    tool_call(
                        5,
                        "explain_query",
                        "Explain churn query",
                        &format!(
                            "{{\n  {connection},\n  \"analyze\": true,\n  \"buffers\": true,\n  \"sql\": {churn_sql}\n}}"
                        ),
                        ToolStatus::Succeeded,
                        Some(1_910),
                        Some(ToolOutput::Text(CHURN_PLAN.into())),
                    ),
                    text(SPEED_UP),
                    tool_call(
                        6,
                        "create_index",
                        "Create idx_orders_user_paid_placed",
                        &format!(
                            "{{\n  {connection},\n  \"table\": \"public.orders\",\n  \"name\": \"idx_orders_user_paid_placed\",\n  \"columns\": [\"user_id\", \"placed_at DESC\"],\n  \"where\": \"status = 'paid'\",\n  \"concurrently\": true\n}}"
                        ),
                        ToolStatus::AwaitingApproval,
                        None,
                        Some(ToolOutput::Sql(CREATE_INDEX.into())),
                    ),
                    text(
                        "This changes the database, so it needs your approval. Production · Core is in **read-only mode**: approving runs this one statement in a separate write session as `cryo_owner`.",
                    ),
                ],
            ),
        ],
    }
}
