use crate::QueryLanguage;

pub const COHORT_REVENUE: &str = "\
-- Monthly recurring revenue by signup cohort and plan
WITH cohorts AS (
    SELECT
        u.id,
        date_trunc('month', u.created_at) AS cohort_month,
        u.plan
    FROM public.users AS u
    WHERE u.created_at >= now() - INTERVAL '12 months'
),
revenue AS (
    SELECT
        o.user_id,
        sum(o.total) FILTER (WHERE o.status = 'paid') AS paid_total
    FROM public.orders AS o
    GROUP BY o.user_id
)
SELECT
    to_char(c.cohort_month, 'YYYY-MM') AS cohort,
    c.plan,
    count(*) AS customers,
    round(sum(r.paid_total) / 12.0, 2) AS mrr,
    round(avg(r.paid_total), 2) AS avg_ltv,
    round(100.0 * count(*) FILTER (WHERE r.paid_total IS NULL) / count(*), 1) AS churn_pct
FROM cohorts AS c
LEFT JOIN revenue AS r ON r.user_id = c.id
GROUP BY 1, 2
ORDER BY cohort DESC, mrr DESC;";

pub const LIVE_EVENTS: &str = "\
SELECT
    toStartOfMinute(ts) AS ts,
    event,
    user_id,
    path,
    duration_ms,
    country,
    session_id
FROM analytics.events
WHERE ts >= now() - INTERVAL 1 HOUR
  AND event IN ('page_view', 'signup', 'purchase')
ORDER BY ts DESC
LIMIT 50000;";

pub const CHURN_BY_PLAN: &str = "\
WITH last_paid AS (
    SELECT
        o.user_id,
        max(o.placed_at) AS last_paid_at,
        count(*) AS paid_orders
    FROM public.orders AS o
    WHERE o.status = 'paid'
    GROUP BY o.user_id
)
SELECT
    u.plan,
    CASE
        WHEN u.created_at >= now() - INTERVAL '3 months' THEN '< 3 months'
        ELSE '3-6 months'
    END AS tenure,
    count(*) AS customers,
    count(*) FILTER (WHERE NOT u.active OR coalesce(lp.last_paid_at, u.created_at) < now() - INTERVAL '60 days') AS churned,
    round(100.0 * count(*) FILTER (WHERE NOT u.active OR coalesce(lp.last_paid_at, u.created_at) < now() - INTERVAL '60 days') / count(*), 1) AS churn_pct,
    round(avg(coalesce(lp.paid_orders, 0)), 1) AS avg_paid_orders
FROM public.users AS u
LEFT JOIN last_paid AS lp ON lp.user_id = u.id
WHERE u.created_at >= now() - INTERVAL '6 months'
GROUP BY 1, 2
ORDER BY churn_pct DESC;";

pub fn select_all(object: &str, language: QueryLanguage) -> String {
    match language {
        QueryLanguage::Sql | QueryLanguage::Cql => {
            format!("SELECT *\nFROM {object}\nORDER BY 1 DESC\nLIMIT 500;")
        }
        QueryLanguage::MongoQuery => format!("db.{object}.find({{}}).limit(500)"),
        QueryLanguage::RedisCommands => format!("SCAN 0 MATCH {object} COUNT 500"),
    }
}
