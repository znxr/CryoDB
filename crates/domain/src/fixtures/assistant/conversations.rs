use super::build::{assistant, code, json_string, table, text, thinking, tool_call, user};
use crate::{ConnectionId, Conversation, ToolOutput, ToolStatus};

const TLS_DOCS: &str = "\
1. Drivers › SQL Server › Encryption: Encrypt=strict (TDS 8.0) validates the server certificate against the system trust store before login.
2. Troubleshooting › TLS: \"certificate signed by unknown authority\" means the issuing CA is not trusted on this machine.
3. Connections › Advanced: TrustServerCertificate=yes skips validation and is not recommended for production.";

const TLS_ANSWER: &str = "\
The handshake fails because **erp-sql01.corp presents a certificate issued by CORP-ROOT-CA-2019**, and that CA is not in this machine's trust store. With `Encrypt=strict` the driver validates the certificate before login, so the connection never reaches authentication.

- **Recommended:** import `CORP-ROOT-CA-2019` into the system trust store and reconnect.
- **Alternative:** keep `Encrypt=mandatory` and point the connection's SSL tab at the CA file.
- **Avoid on production:** `TrustServerCertificate=yes` turns validation off entirely.

The last successful query on Legacy ERP ran on **Oct 14**, so the server certificate was most likely renewed after that date.";

const MEMORY_ANSWER: &str = "\
`groupArray(path)` keeps every path of every user in memory until the aggregation finishes. Over 30 days that needs about **9.32 GiB**, just above the 9.31 GiB per-query limit.

Options, cheapest first:

- Cap the array with `groupArray(50)(path)` so each user keeps at most 50 paths.
- Pre-filter to the events you need, for example `event = 'page_view'`.
- Let ClickHouse spill to disk with `max_bytes_before_external_group_by` set to about half the limit.";

const MEMORY_FIX: &str = "\
SELECT user_id, groupArray(50)(path) AS journey
FROM analytics.events
WHERE ts >= now() - INTERVAL 30 DAY
  AND event = 'page_view'
GROUP BY user_id
SETTINGS max_bytes_before_external_group_by = 5000000000;";

const REFUND_SQL: &str = "\
SELECT
    COUNT(DISTINCT c.id) AS charges,
    COUNT(r.id) AS refunds,
    ROUND(100 * COUNT(r.id) / COUNT(DISTINCT c.id), 2) AS refund_pct
FROM charges c
LEFT JOIN refunds r ON r.charge_id = c.id
WHERE c.created_at >= '2026-10-01';";

const QUALITY_CHECKS: &str = "\
SELECT 'orphaned order' AS check_name, count(*) AS failures
FROM public.orders AS o
LEFT JOIN public.users AS u ON u.id = o.user_id
WHERE u.id IS NULL
UNION ALL
SELECT 'shipped before placed', count(*)
FROM public.orders
WHERE shipped_at < placed_at
UNION ALL
SELECT 'paid with zero total', count(*)
FROM public.orders
WHERE status = 'paid' AND total = 0
UNION ALL
SELECT 'pending for more than 7 days', count(*)
FROM public.orders
WHERE status = 'pending' AND placed_at < now() - INTERVAL '7 days';";

pub(super) fn legacy_erp_tls() -> Conversation {
    Conversation {
        id: 2,
        title: "Legacy ERP certificate error".into(),
        updated: "23m ago".into(),
        connection: Some(ConnectionId(8)),
        messages: vec![
            user(
                5,
                "09:13",
                "Legacy ERP keeps failing with \"certificate signed by unknown authority\". What changed?",
            ),
            assistant(
                6,
                "09:13",
                vec![
                    tool_call(
                        7,
                        "search_docs",
                        "Search docs for the TLS error",
                        "{\n  \"query\": \"sql server certificate signed by unknown authority encrypt strict\",\n  \"limit\": 3\n}",
                        ToolStatus::Succeeded,
                        Some(120),
                        Some(ToolOutput::Text(TLS_DOCS.into())),
                    ),
                    text(TLS_ANSWER),
                ],
            ),
        ],
    }
}

pub(super) fn journey_memory_limit() -> Conversation {
    Conversation {
        id: 3,
        title: "Journey query ran out of memory".into(),
        updated: "Yesterday".into(),
        connection: Some(ConnectionId(2)),
        messages: vec![
            user(
                7,
                "17:41",
                "My journey query failed with MEMORY_LIMIT_EXCEEDED. How do I fix it?",
            ),
            assistant(
                8,
                "17:41",
                vec![
                    thinking(
                        "groupArray over 30 days of events per user materialises every path in memory before returning. The error says it would use 9.32 GiB against a 9.31 GiB limit, so a small reduction is enough.",
                    ),
                    text(MEMORY_ANSWER),
                    code("sql", MEMORY_FIX),
                ],
            ),
        ],
    }
}

pub(super) fn refund_rate() -> Conversation {
    Conversation {
        id: 4,
        title: "October refund rate".into(),
        updated: "Oct 21".into(),
        connection: Some(ConnectionId(3)),
        messages: vec![
            user(
                9,
                "15:02",
                "What's our refund rate this month on staging billing?",
            ),
            assistant(
                10,
                "15:02",
                vec![
                    text("I'll count October charges and the refunds linked to them."),
                    tool_call(
                        8,
                        "run_query",
                        "Refund rate for October",
                        &format!(
                            "{{\n  \"connection\": \"Staging · Billing\",\n  \"read_only\": true,\n  \"sql\": {}\n}}",
                            json_string(REFUND_SQL)
                        ),
                        ToolStatus::Succeeded,
                        Some(41),
                        Some(table(
                            &["charges", "refunds", "refund_pct"],
                            &[&["6412", "158", "2.46"]],
                        )),
                    ),
                    text(
                        "The refund rate for October is **2.46%**: 158 refunds on 6,412 charges.\n\nKeep in mind this is the staging copy, refreshed nightly from production, so today's refunds are not included yet.",
                    ),
                ],
            ),
        ],
    }
}

pub(super) fn order_quality_checks() -> Conversation {
    let connection = "\"connection\": \"Production · Core\"";
    Conversation {
        id: 5,
        title: "Morning data quality checks".into(),
        updated: "Oct 19".into(),
        connection: None,
        messages: vec![
            user(
                11,
                "08:47",
                "Draft a few data quality checks I can run every morning on orders.",
            ),
            assistant(
                12,
                "08:47",
                vec![
                    tool_call(
                        9,
                        "sample_rows",
                        "Sample public.customers",
                        &format!(
                            "{{\n  {connection},\n  \"table\": \"public.customers\",\n  \"limit\": 5\n}}"
                        ),
                        ToolStatus::Failed,
                        Some(6),
                        Some(ToolOutput::Text(
                            "ERROR:  relation \"public.customers\" does not exist\nLINE 1: SELECT * FROM public.customers LIMIT 5\n                      ^"
                                .into(),
                        )),
                    ),
                    text("There is no `customers` table; orders link to `users`. Sampling orders instead."),
                    tool_call(
                        10,
                        "sample_rows",
                        "Sample public.orders",
                        &format!(
                            "{{\n  {connection},\n  \"table\": \"public.orders\",\n  \"limit\": 5\n}}"
                        ),
                        ToolStatus::Succeeded,
                        Some(9),
                        Some(table(
                            &["id", "user_id", "status", "total", "currency", "placed_at"],
                            &[
                                &["873402", "41872", "paid", "129.90", "USD", "2026-10-19 08:41:51"],
                                &["873401", "38211", "shipped", "54.20", "EUR", "2026-10-19 08:38:44"],
                                &["873400", "44090", "pending", "18.99", "USD", "2026-10-19 08:35:13"],
                                &["873399", "36527", "paid", "312.00", "GBP", "2026-10-19 08:32:02"],
                                &["873398", "47703", "refunded", "76.45", "MXN", "2026-10-19 08:29:37"],
                            ],
                        )),
                    ),
                    text(
                        "Here are four checks in one statement. Each row counts failures, so anything above **0** needs a look:\n\n- **Orphaned orders** whose `user_id` no longer exists.\n- **Shipped before placed**, which the `NOT VALID` check constraint does not catch for old rows.\n- **Paid with zero total**, usually a broken coupon.\n- **Pending for more than 7 days**, stuck in checkout.",
                    ),
                    code("sql", QUALITY_CHECKS),
                    text("Save it to the **Data quality** folder to run it from the sidebar each morning."),
                ],
            ),
        ],
    }
}
