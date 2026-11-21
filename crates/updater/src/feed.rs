use std::time::Duration;

use crate::manifest::{Artifact, Manifest, PROTOCOL};

pub const PUBLIC_KEY: &str = "b7622eb12096f9dbe29f1311f5c0012cf44be88e09647d87db7a053ecbccbd5f";

pub const FEEDS: [&str; 2] = [
    "https://cryo.znxr.dev/cryo.json",
    "https://cryodb.znxr.dev/cryo.json",
];

const KEY_ENV: &str = "CRYO_UPDATE_PUBKEY";
const FEED_LIMIT: usize = 256 * 1024;
const FEED_ENV: &str = "CRYO_UPDATE_MANIFEST_URL";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub artifact: Artifact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    UpToDate,
    Available(Release),
    Unsupported,
}

fn env_value(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn public_key() -> String {
    env_value(KEY_ENV).unwrap_or_else(|| PUBLIC_KEY.to_string())
}

pub fn feeds() -> Vec<String> {
    match env_value(FEED_ENV) {
        Some(url) => vec![url],
        None => FEEDS.iter().map(|url| url.to_string()).collect(),
    }
}

pub fn artifact_key() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("cryo-linux-x64"),
        ("windows", "x86_64") => Some("cryo-windows-x64"),
        ("macos", "aarch64") => Some("cryo-macos-arm64"),
        ("macos", "x86_64") => Some("cryo-macos-x64"),
        _ => None,
    }
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (
        semver::Version::parse(candidate),
        semver::Version::parse(current),
    ) {
        (Ok(candidate), Ok(current)) => candidate > current,
        _ => false,
    }
}

pub fn evaluate(
    manifest: &Manifest,
    public_key: &str,
    current: &str,
    kind: Option<&str>,
) -> Result<Check, String> {
    manifest.verify(public_key)?;
    if manifest.protocol != PROTOCOL {
        return Err(format!(
            "the update feed speaks protocol {}, this build speaks {PROTOCOL}",
            manifest.protocol
        ));
    }
    let Some(kind) = kind else {
        return Ok(Check::Unsupported);
    };
    if !is_newer(&manifest.version, current) {
        return Ok(Check::UpToDate);
    }
    Ok(match manifest.artifacts.get(kind) {
        Some(artifact) => Check::Available(Release {
            version: manifest.version.clone(),
            artifact: artifact.clone(),
        }),
        None => Check::UpToDate,
    })
}

pub fn client(current: &str) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(15))
        .user_agent(format!("Cryo/{current}"))
        .build()
        .map_err(|error| format!("could not prepare the update check: {error}"))
}

async fn fetch(http: &reqwest::Client, url: &str) -> Result<Manifest, String> {
    let response = http
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("{url}: {error}"))?;
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = futures::StreamExt::next(&mut stream).await {
        let chunk = chunk.map_err(|error| format!("{url}: {error}"))?;
        if body.len() + chunk.len() > FEED_LIMIT {
            return Err(format!("{url}: the update feed is too large"));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|error| format!("{url}: {error}"))
}

pub async fn check(http: &reqwest::Client, current: &str) -> Result<Check, String> {
    let key = public_key();
    let mut errors = Vec::new();
    for url in feeds() {
        match fetch(http, &url).await {
            Ok(manifest) => match evaluate(&manifest, &key, current, artifact_key()) {
                Ok(check) => return Ok(check),
                Err(error) => errors.push(format!("{url}: {error}")),
            },
            Err(error) => errors.push(error),
        }
    }
    Err(errors.join("\n"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::manifest;

    const SEED: [u8; 32] = [3; 32];

    fn signed(version: &str, protocol: u32) -> Manifest {
        let mut artifacts = BTreeMap::new();
        artifacts.insert(
            String::from("cryo-linux-x64"),
            Artifact {
                url: String::from("https://example.test/Cryo.AppImage"),
                sha256: String::from("00"),
                size: 1,
            },
        );
        let mut manifest = Manifest {
            version: version.to_string(),
            protocol,
            pub_date: String::from("2026-11-21T00:00:00Z"),
            artifacts,
            signature: String::new(),
        };
        manifest.sign(&SEED).unwrap();
        manifest
    }

    #[test]
    fn versions_compare_as_semver() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
        assert!(!is_newer("garbage", "1.0.0"));
    }

    #[test]
    fn only_a_newer_signed_release_for_this_platform_is_offered() {
        let key = manifest::public_key(&SEED);
        let newer = signed("1.0.1", PROTOCOL);
        assert!(matches!(
            evaluate(&newer, &key, "1.0.0", Some("cryo-linux-x64")),
            Ok(Check::Available(release)) if release.version == "1.0.1"
        ));
        assert_eq!(
            evaluate(&newer, &key, "1.0.0", Some("cryo-windows-x64")),
            Ok(Check::UpToDate)
        );
        assert_eq!(
            evaluate(&newer, &key, "1.0.1", Some("cryo-linux-x64")),
            Ok(Check::UpToDate)
        );
        assert_eq!(evaluate(&newer, &key, "1.0.0", None), Ok(Check::Unsupported));
        assert!(evaluate(&signed("1.0.1", 2), &key, "1.0.0", Some("cryo-linux-x64")).is_err());
        assert!(evaluate(&newer, PUBLIC_KEY, "1.0.0", Some("cryo-linux-x64")).is_err());
    }
}
