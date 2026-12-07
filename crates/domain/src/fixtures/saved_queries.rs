use crate::{
    ConnectionId, SavedQuery,
    fixtures::{CHURN_BY_PLAN, COHORT_REVENUE, LIVE_EVENTS},
};

struct Seed {
    folder: &'static str,
    name: &'static str,
    description: &'static str,
    statement: &'static str,
    connection: Option<u32>,
    tags: &'static [&'static str],
    shared: bool,
    starred: bool,
    owner: &'static str,
    updated: &'static str,
}

const YOU: &str = "You";

const SEEDS: &[Seed] = &[
    Seed {
        folder: "Revenue",
        name: "Cohort revenue by plan",
        description: "MRR, average LTV and churn for every monthly signup cohort over the last year.",
        statement: COHORT_REVENUE,
        connection: Some(1),
        tags: &["mrr", "cohorts"],
        shared: true,
        starred: true,
        owner: "Lucía Navarro",
        updated: "2h ago",
    },
    Seed {
        folder: "Revenue",
        name: "Churn by plan and tenure",
        description: "Saved from the assistant analysis: churn rate per plan, split by accounts younger and older than 3 months.",
        statement: CHURN_BY_PLAN,
        connection: Some(1),
        tags: &["churn", "assistant"],
        shared: false,
        starred: true,
        owner: YOU,
        updated: "3m ago",
    },
    Seed {
        folder: "Revenue",
        name: "Monthly revenue with deltas",
        description: "Last 12 months from revenue_by_month with month-over-month change.",
        statement: "\
SELECT
    month,
    revenue,
    revenue - lag(revenue) OVER (ORDER BY month) AS delta,
    round(100.0 * (revenue / nullif(lag(revenue) OVER (ORDER BY month), 0) - 1), 1) AS delta_pct
FROM public.revenue_by_month
ORDER BY month DESC
LIMIT 12;",
        connection: Some(1),
        tags: &["mrr", "finance"],
        shared: true,
        starred: false,
        owner: "Mateo Rojas",
        updated: "Yesterday",
    },
    Seed {
        folder: "Revenue",
        name: "Top accounts by charges",
        description: "Accounts ranked by total charged amount on the billing staging copy.",
        statement: "\
SELECT a.id, a.owner, SUM(c.amount) AS charged, COUNT(*) AS charges
FROM accounts a
JOIN charges c ON c.account_id = a.id
GROUP BY a.id, a.owner
ORDER BY charged DESC
LIMIT 100;",
        connection: Some(3),
        tags: &["billing"],
        shared: true,
        starred: false,
        owner: "Camila Herrera",
        updated: "Oct 20",
    },
    Seed {
        folder: "Revenue",
        name: "Refund rate by reason",
        description: "Share of charges refunded, grouped by the refund reason code.",
        statement: "\
SELECT
    r.reason,
    COUNT(*) AS refunds,
    ROUND(100 * COUNT(*) / (SELECT COUNT(*) FROM charges), 2) AS refund_pct
FROM refunds r
GROUP BY r.reason
ORDER BY refunds DESC;",
        connection: Some(3),
        tags: &["billing", "refunds"],
        shared: true,
        starred: false,
        owner: "Camila Herrera",
        updated: "Oct 16",
    },
    Seed {
        folder: "Growth",
        name: "Signups per day (30d)",
        description: "Daily signups from the daily_metrics materialized view.",
        statement: "\
SELECT day, signups
FROM public.daily_metrics
WHERE day >= current_date - 30
ORDER BY day;",
        connection: Some(1),
        tags: &["signups"],
        shared: true,
        starred: true,
        owner: "Diego Castillo",
        updated: "Oct 21",
    },
    Seed {
        folder: "Growth",
        name: "Live events (last hour)",
        description: "Raw page views, signups and purchases from the warehouse, newest first.",
        statement: LIVE_EVENTS,
        connection: Some(2),
        tags: &["events", "realtime"],
        shared: true,
        starred: false,
        owner: "Lucía Navarro",
        updated: "Oct 18",
    },
    Seed {
        folder: "Growth",
        name: "Funnel: view → signup → purchase",
        description: "7-day conversion funnel using windowFunnel with a 24h window.",
        statement: "\
SELECT level, count() AS users
FROM (
    SELECT
        user_id,
        windowFunnel(86400)(ts, event = 'page_view', event = 'signup', event = 'purchase') AS level
    FROM analytics.events
    WHERE ts >= now() - INTERVAL 7 DAY
    GROUP BY user_id
)
GROUP BY level
ORDER BY level;",
        connection: Some(2),
        tags: &["funnel", "events"],
        shared: true,
        starred: false,
        owner: "Mateo Rojas",
        updated: "Oct 15",
    },
    Seed {
        folder: "Ops",
        name: "Active connections",
        description: "Sessions currently running a statement on the core database.",
        statement: "\
SELECT pid, usename, application_name, state, query_start, left(query, 80) AS query
FROM pg_stat_activity
WHERE state = 'active'
ORDER BY query_start;",
        connection: Some(1),
        tags: &["postgres", "monitoring"],
        shared: true,
        starred: true,
        owner: "Camila Herrera",
        updated: "Oct 22",
    },
    Seed {
        folder: "Ops",
        name: "Long-running queries",
        description: "Anything not idle for more than 30 seconds.",
        statement: "\
SELECT pid, now() - query_start AS runtime, state, left(query, 120) AS query
FROM pg_stat_activity
WHERE state <> 'idle'
  AND now() - query_start > INTERVAL '30 seconds'
ORDER BY runtime DESC;",
        connection: Some(1),
        tags: &["postgres", "monitoring"],
        shared: true,
        starred: false,
        owner: "Camila Herrera",
        updated: "Oct 22",
    },
    Seed {
        folder: "Ops",
        name: "Dead tuples by table",
        description: "Tables with the most dead tuples and when autovacuum last ran.",
        statement: "\
SELECT
    relname,
    n_live_tup,
    n_dead_tup,
    round(100.0 * n_dead_tup / greatest(n_live_tup, 1), 1) AS dead_pct,
    last_autovacuum
FROM pg_stat_user_tables
ORDER BY n_dead_tup DESC
LIMIT 20;",
        connection: Some(1),
        tags: &["postgres", "vacuum"],
        shared: true,
        starred: false,
        owner: "Diego Castillo",
        updated: "Oct 19",
    },
    Seed {
        folder: "Ops",
        name: "Warehouse running queries",
        description: "ClickHouse queries in flight with elapsed time and memory.",
        statement: "\
SELECT query_id, user, elapsed, formatReadableSize(memory_usage) AS memory, query
FROM system.processes
ORDER BY elapsed DESC;",
        connection: Some(2),
        tags: &["clickhouse", "monitoring"],
        shared: true,
        starred: false,
        owner: "Diego Castillo",
        updated: "Oct 11",
    },
    Seed {
        folder: "Data quality",
        name: "Orders without a user",
        description: "Orphaned orders whose user_id no longer exists in users.",
        statement: "\
SELECT o.id, o.user_id, o.placed_at
FROM public.orders AS o
LEFT JOIN public.users AS u ON u.id = o.user_id
WHERE u.id IS NULL;",
        connection: Some(1),
        tags: &["integrity", "orders"],
        shared: true,
        starred: false,
        owner: "Mateo Rojas",
        updated: "Oct 17",
    },
    Seed {
        folder: "Data quality",
        name: "Duplicate emails (case-insensitive)",
        description: "Users sharing the same email once lower-cased.",
        statement: "\
SELECT lower(email) AS email, count(*) AS accounts
FROM public.users
GROUP BY 1
HAVING count(*) > 1
ORDER BY 2 DESC;",
        connection: Some(1),
        tags: &["integrity", "users"],
        shared: true,
        starred: false,
        owner: "Mateo Rojas",
        updated: "Oct 17",
    },
    Seed {
        folder: "Data quality",
        name: "Shipped before placed",
        description: "Orders whose shipped_at precedes placed_at.",
        statement: "\
SELECT id, status, placed_at, shipped_at
FROM public.orders
WHERE shipped_at < placed_at
ORDER BY placed_at DESC;",
        connection: Some(1),
        tags: &["integrity", "orders"],
        shared: false,
        starred: false,
        owner: YOU,
        updated: "Oct 13",
    },
    Seed {
        folder: "Personal",
        name: "Plan mix scratch",
        description: "Quick look at users and average MRR per plan.",
        statement: "\
SELECT plan, count(*) AS users, round(avg(mrr), 2) AS avg_mrr
FROM public.users
GROUP BY plan
ORDER BY users DESC;",
        connection: Some(1),
        tags: &["scratch"],
        shared: false,
        starred: false,
        owner: YOU,
        updated: "Today",
    },
    Seed {
        folder: "Personal",
        name: "Search notes",
        description: "Full-text-ish search over the playground notes.",
        statement: "SELECT id, body FROM notes WHERE body LIKE '%' || :term || '%' ORDER BY id DESC;",
        connection: Some(7),
        tags: &["sqlite"],
        shared: false,
        starred: true,
        owner: YOU,
        updated: "Oct 20",
    },
    Seed {
        folder: "Personal",
        name: "Date spine (30 days)",
        description: "Reusable snippet that generates one row per day; works on any PostgreSQL connection.",
        statement: "\
SELECT generate_series(
    date_trunc('day', now()) - INTERVAL '29 days',
    date_trunc('day', now()),
    INTERVAL '1 day'
)::date AS day;",
        connection: None,
        tags: &["snippet"],
        shared: false,
        starred: false,
        owner: YOU,
        updated: "Sep 30",
    },
];

pub fn saved_queries() -> Vec<SavedQuery> {
    SEEDS
        .iter()
        .zip(1..)
        .map(|(seed, id)| SavedQuery {
            id,
            folder: seed.folder.into(),
            name: seed.name.into(),
            description: seed.description.into(),
            statement: seed.statement.into(),
            connection: seed.connection.map(ConnectionId),
            tags: seed.tags.iter().map(|tag| (*tag).into()).collect(),
            shared: seed.shared,
            starred: seed.starred,
            owner: seed.owner.into(),
            updated: seed.updated.into(),
            updated_at: 0,
        })
        .collect()
}
