#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct PlanNode {
    pub depth: usize,
    pub title: String,
    pub cost: Option<f64>,
    pub rows: Option<f64>,
    pub actual_ms: Option<f64>,
    pub details: Vec<String>,
    pub own_cost: Option<f64>,
}

fn number_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let start = text.find(key)? + key.len();
    let rest = &text[start..];
    let end = rest
        .find(|ch: char| !(ch.is_ascii_digit() || matches!(ch, '.' | 'e' | 'E' | '+' | '-')))
        .unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

fn range_end(value: &str) -> Option<f64> {
    value.rsplit("..").next()?.parse().ok()
}

fn estimates(line: &str) -> (Option<f64>, Option<f64>, Option<f64>) {
    let Some(open) = line.find("(cost=") else {
        let actual = line
            .find("(actual time=")
            .and_then(|at| number_after(&line[at..], "actual time="))
            .and_then(range_end);
        return (None, None, actual);
    };
    let close = line[open..].find(')').map_or(line.len(), |end| open + end);
    let estimate = &line[open..close];
    let cost = number_after(estimate, "cost=").and_then(range_end);
    let rows = number_after(estimate, "rows=").and_then(|rows| rows.parse().ok());
    let actual = line[close..]
        .find("(actual time=")
        .and_then(|at| number_after(&line[close + at..], "actual time="))
        .and_then(range_end);
    (cost, rows, actual)
}

fn title_of(line: &str) -> String {
    let end = ["  (cost=", " (cost=", "  (actual", " (actual"]
        .iter()
        .filter_map(|marker| line.find(marker))
        .min()
        .unwrap_or(line.len());
    line[..end].trim().to_string()
}

fn node(depth: usize, line: &str) -> PlanNode {
    let (cost, rows, actual_ms) = estimates(line);
    PlanNode {
        depth,
        title: title_of(line),
        cost,
        rows,
        actual_ms,
        details: Vec::new(),
        own_cost: None,
    }
}

fn parse_sqlite(text: &str) -> Option<Vec<PlanNode>> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "QUERY PLAN" {
        return None;
    }
    let nodes: Vec<PlanNode> = lines
        .filter_map(|line| {
            let at = line.find("--")?;
            Some(node(at / 3, &line[at + 2..]))
        })
        .collect();
    (!nodes.is_empty()).then_some(nodes)
}

fn parse_arrows(text: &str) -> Option<Vec<PlanNode>> {
    let mut nodes: Vec<PlanNode> = Vec::new();
    let mut indents: Vec<usize> = Vec::new();
    let mut arrows = 0;
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("->") {
            arrows += 1;
            let position = indent + 1;
            while indents.last().is_some_and(|last| *last >= position) {
                indents.pop();
            }
            nodes.push(node(indents.len(), rest));
            indents.push(position);
        } else if index == 0 || nodes.is_empty() {
            nodes.push(node(0, trimmed));
            indents.clear();
            indents.push(0);
        } else if indent == 0 {
            continue;
        } else if let Some(last) = nodes.last_mut() {
            last.details.push(trimmed.to_string());
        }
    }
    let costed = nodes.iter().any(|node| node.cost.is_some());
    (arrows > 0 || (nodes.len() == 1 && costed)).then_some(nodes)
}

fn own_costs(nodes: &mut [PlanNode]) {
    for index in 0..nodes.len() {
        let Some(total) = nodes[index].cost else {
            continue;
        };
        let depth = nodes[index].depth;
        let children: f64 = nodes[index + 1..]
            .iter()
            .take_while(|child| child.depth > depth)
            .filter(|child| child.depth == depth + 1)
            .filter_map(|child| child.cost)
            .sum();
        nodes[index].own_cost = Some((total - children).max(0.));
    }
}

pub(crate) fn parse_plan(text: &str) -> Option<Vec<PlanNode>> {
    let mut nodes = parse_sqlite(text).or_else(|| parse_arrows(text))?;
    own_costs(&mut nodes);
    Some(nodes)
}

pub(crate) fn compact_number(value: f64) -> String {
    let magnitude = value.abs();
    if magnitude >= 1e9 {
        format!("{:.1}B", value / 1e9)
    } else if magnitude >= 1e6 {
        format!("{:.1}M", value / 1e6)
    } else if magnitude >= 10_000. {
        format!("{:.0}k", value / 1e3)
    } else if magnitude >= 100. || value.fract() == 0. {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POSTGRES: &str = "Sort  (cost=25.10..25.60 rows=200 width=40)\n  Sort Key: o.total\n  ->  Hash Join  (cost=1.09..17.45 rows=200 width=40)\n        Hash Cond: (o.user_id = u.id)\n        ->  Seq Scan on orders o  (cost=0.00..12.00 rows=200 width=12)\n              Filter: (total > 10)\n        ->  Hash  (cost=1.04..1.04 rows=4 width=36)\n              ->  Seq Scan on users u  (cost=0.00..1.04 rows=4 width=36)\nPlanning Time: 0.1 ms";

    #[test]
    fn postgres_plans_become_a_tree_with_own_costs() {
        let nodes = parse_plan(POSTGRES).unwrap();
        let shape: Vec<(usize, &str)> = nodes
            .iter()
            .map(|node| (node.depth, node.title.as_str()))
            .collect();
        assert_eq!(
            shape,
            [
                (0, "Sort"),
                (1, "Hash Join"),
                (2, "Seq Scan on orders o"),
                (2, "Hash"),
                (3, "Seq Scan on users u"),
            ]
        );
        assert_eq!(nodes[0].details, ["Sort Key: o.total"]);
        assert_eq!(nodes[2].details, ["Filter: (total > 10)"]);
        assert_eq!(nodes[1].cost, Some(17.45));
        assert_eq!(nodes[1].rows, Some(200.));
        let own = nodes[1].own_cost.unwrap();
        assert!((own - 4.41).abs() < 1e-9, "{own}");
        assert_eq!(nodes[4].own_cost, Some(1.04));
    }

    #[test]
    fn mysql_tree_and_analyze_times_are_read() {
        let text = "-> Limit: 5 row(s)  (cost=2.50 rows=5) (actual time=0.05..0.07 rows=5 loops=1)\n    -> Nested loop inner join  (cost=2.50 rows=5)\n        -> Table scan on o  (cost=0.75 rows=5)\n        -> Single-row index lookup on u using PRIMARY (id=o.user_id)  (cost=0.27 rows=1)";
        let nodes = parse_plan(text).unwrap();
        assert_eq!(nodes.len(), 4);
        assert_eq!(nodes[0].actual_ms, Some(0.07));
        assert_eq!(nodes[3].depth, 2);
        assert_eq!(
            nodes[3].title,
            "Single-row index lookup on u using PRIMARY (id=o.user_id)"
        );
        assert_eq!(nodes[1].own_cost, Some(1.48));
    }

    #[test]
    fn sqlite_trees_keep_their_depth_and_tables_are_left_as_text() {
        let text = "QUERY PLAN\n|--SCAN users\n`--SEARCH orders USING INDEX idx (user_id=?)\n   `--USE TEMP B-TREE FOR ORDER BY";
        let nodes = parse_plan(text).unwrap();
        assert_eq!(
            nodes.iter().map(|node| node.depth).collect::<Vec<_>>(),
            [0, 0, 1]
        );
        assert_eq!(nodes[1].title, "SEARCH orders USING INDEX idx (user_id=?)");
        assert_eq!(parse_plan("id | table\n---+------\n1  | users"), None);
        assert_eq!(parse_plan(""), None);
        let single = parse_plan("Seq Scan on t  (cost=0.00..1.01 rows=1 width=4)").unwrap();
        assert_eq!(single.len(), 1);
    }

    #[test]
    fn numbers_are_shortened() {
        assert_eq!(compact_number(1.5), "1.50");
        assert_eq!(compact_number(200.), "200");
        assert_eq!(compact_number(15_300.), "15k");
        assert_eq!(compact_number(2_400_000.), "2.4M");
    }
}
