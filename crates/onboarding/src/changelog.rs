const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub sections: Vec<(String, Vec<String>)>,
}

pub fn parse(text: &str) -> Vec<Release> {
    let mut releases: Vec<Release> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("## [") {
            let (version, tail) = rest.split_once(']').unwrap_or((rest, ""));
            releases.push(Release {
                version: version.trim().to_string(),
                date: tail.trim_start_matches([' ', '-']).trim().to_string(),
                sections: Vec::new(),
            });
        } else if let Some(title) = line.strip_prefix("### ") {
            if let Some(release) = releases.last_mut() {
                release
                    .sections
                    .push((title.trim().to_string(), Vec::new()));
            }
        } else if let Some(item) = line.trim_start().strip_prefix("- ") {
            if let Some((_, items)) = releases
                .last_mut()
                .and_then(|release| release.sections.last_mut())
            {
                items.push(item.trim().to_string());
            }
        } else if !line.trim().is_empty()
            && line.starts_with("  ")
            && let Some(last) = releases
                .last_mut()
                .and_then(|release| release.sections.last_mut())
                .and_then(|(_, items)| items.last_mut())
        {
            last.push(' ');
            last.push_str(line.trim());
        }
    }
    releases
}

pub fn release(version: &str) -> Option<Release> {
    parse(CHANGELOG)
        .into_iter()
        .find(|release| release.version == version)
}

pub fn latest() -> Option<Release> {
    parse(CHANGELOG).into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_releases_and_sections() {
        let releases = parse(
            "# Changelog\n\nintro\n\n## [1.2.0] - 2026-01-02\n\n### Added\n\n- One\n- Two\n  continues\n\n### Fixed\n\n- Three\n\n## [1.1.0] - 2025-12-01\n\n### Added\n\n- Old\n",
        );
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[0].version, "1.2.0");
        assert_eq!(releases[0].date, "2026-01-02");
        assert_eq!(releases[0].sections[0].1, vec!["One", "Two continues"]);
        assert_eq!(releases[0].sections[1].0, "Fixed");
        assert!(release(env!("CARGO_PKG_VERSION")).is_some());
    }
}
