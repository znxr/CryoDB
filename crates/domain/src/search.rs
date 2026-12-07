use std::sync::Arc;

use crate::{Connection, ConnectionId, ObjectId, ObjectKind, SchemaObject};

const PATH_SEPARATOR: &str = " / ";

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SearchHit {
    pub connection: ConnectionId,
    pub object: ObjectId,
    pub kind: ObjectKind,
    pub name: Arc<str>,
    pub path: Arc<str>,
    pub detail: Option<Arc<str>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MatchQuality {
    Exact,
    Prefix,
    Contains,
}

struct Candidate {
    quality: MatchQuality,
    kind_rank: u8,
    hit: SearchHit,
}

pub fn search_catalog(connections: &[Connection], query: &str, limit: usize) -> Vec<SearchHit> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() || limit == 0 {
        return Vec::new();
    }

    let mut candidates = Vec::new();
    for connection in connections {
        let mut segments = vec![&*connection.name];
        collect(
            &connection.objects,
            connection.id,
            &needle,
            &mut segments,
            &mut candidates,
        );
    }

    candidates.sort_by_key(|candidate| (candidate.quality, candidate.kind_rank));
    candidates
        .into_iter()
        .take(limit)
        .map(|candidate| candidate.hit)
        .collect()
}

fn collect<'a>(
    objects: &'a [SchemaObject],
    connection: ConnectionId,
    needle: &str,
    segments: &mut Vec<&'a str>,
    candidates: &mut Vec<Candidate>,
) {
    for object in objects {
        let is_group = object.kind == ObjectKind::Group;
        if !is_group && let Some(quality) = match_quality(&object.name, needle) {
            candidates.push(Candidate {
                quality,
                kind_rank: kind_rank(object.kind),
                hit: SearchHit {
                    connection,
                    object: object.id,
                    kind: object.kind,
                    name: object.name.clone(),
                    path: segments.join(PATH_SEPARATOR).into(),
                    detail: object.detail.clone(),
                },
            });
        }

        if !object.has_children() {
            continue;
        }
        if is_group {
            collect(&object.children, connection, needle, segments, candidates);
        } else {
            segments.push(&object.name);
            collect(&object.children, connection, needle, segments, candidates);
            segments.pop();
        }
    }
}

fn match_quality(name: &str, needle: &str) -> Option<MatchQuality> {
    let haystack = name.to_lowercase();
    if haystack == needle {
        Some(MatchQuality::Exact)
    } else if haystack.starts_with(needle) {
        Some(MatchQuality::Prefix)
    } else if haystack.contains(needle) {
        Some(MatchQuality::Contains)
    } else {
        None
    }
}

const fn kind_rank(kind: ObjectKind) -> u8 {
    match kind {
        ObjectKind::Table
        | ObjectKind::View
        | ObjectKind::MaterializedView
        | ObjectKind::Collection
        | ObjectKind::Key => 0,
        ObjectKind::Database | ObjectKind::Schema => 1,
        ObjectKind::Function | ObjectKind::Sequence | ObjectKind::Index => 2,
        ObjectKind::Column | ObjectKind::PrimaryKey | ObjectKind::Group => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    #[test]
    fn blank_query_or_zero_limit_returns_nothing() {
        let connections = fixtures::connections();
        assert!(search_catalog(&connections, "   ", 10).is_empty());
        assert!(search_catalog(&connections, "users", 0).is_empty());
    }

    #[test]
    fn matching_ignores_case() {
        let connections = fixtures::connections();
        let hits = search_catalog(&connections, "ORDERS", 50);
        assert!(
            hits.iter()
                .any(|hit| hit.kind == ObjectKind::Table && &*hit.name == "orders")
        );
    }

    #[test]
    fn prefix_matches_rank_before_substring_matches() {
        let connections = fixtures::connections();
        let hits = search_catalog(&connections, "user", 100);
        let starts_with_needle = |hit: &SearchHit| hit.name.to_lowercase().starts_with("user");
        let last_prefix = hits
            .iter()
            .rposition(starts_with_needle)
            .expect("prefix hits");
        let first_substring = hits
            .iter()
            .position(|hit| !starts_with_needle(hit))
            .expect("substring hits");
        assert!(last_prefix < first_substring);
        assert_eq!(&*hits[0].name, "users");
        assert_eq!(hits[0].kind, ObjectKind::Table);
        assert!(hits.iter().any(|hit| &*hit.name == "soft_delete_user"));
    }

    #[test]
    fn exact_match_ranks_first_regardless_of_kind() {
        let connections = fixtures::connections();
        let hits = search_catalog(&connections, "email", 10);
        assert_eq!(&*hits[0].name, "email");
        assert_eq!(hits[0].kind, ObjectKind::Column);
        assert!(hits.iter().any(|hit| &*hit.name == "queue:emails"));
    }

    #[test]
    fn path_lists_ancestors_without_groups() {
        let connections = fixtures::connections();
        let hits = search_catalog(&connections, "email", 10);
        assert_eq!(
            &*hits[0].path,
            "Production · Core / cryo_core / public / users"
        );
        let table = search_catalog(&connections, "users", 1);
        assert_eq!(&*table[0].path, "Production · Core / cryo_core / public");
        assert_eq!(table[0].detail.as_deref(), Some("12.4k"));
    }

    #[test]
    fn groups_are_traversed_but_never_returned() {
        let connections = fixtures::connections();
        let hits = search_catalog(&connections, "views", 50);
        assert!(hits.iter().all(|hit| hit.kind != ObjectKind::Group));
        assert!(hits.iter().any(|hit| &*hit.name == "pageviews"));
    }

    #[test]
    fn hits_carry_connection_ids_across_connections() {
        let connections = fixtures::connections();
        let hits = search_catalog(&connections, "events", 10);
        assert_eq!(hits[0].connection, ConnectionId(2));
        assert_eq!(&*hits[0].path, "Analytics Warehouse / analytics");
        assert!(
            hits.iter()
                .any(|hit| hit.connection == ConnectionId(6) && &*hit.name == "raw_events")
        );
    }

    #[test]
    fn limit_truncates_results() {
        let connections = fixtures::connections();
        assert_eq!(search_catalog(&connections, "id", 3).len(), 3);
    }
}
