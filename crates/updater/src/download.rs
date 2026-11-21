use std::io::Write;
use std::path::Path;

use futures::StreamExt;
use sha2::{Digest, Sha256};

use crate::manifest::Artifact;

fn allowed(url: &reqwest::Url) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => {
            std::env::var_os("CRYO_UPDATE_MANIFEST_URL").is_some()
                && matches!(
                    url.host_str(),
                    Some("127.0.0.1" | "localhost" | "[::1]")
                )
        }
        _ => false,
    }
}

pub async fn download(
    http: &reqwest::Client,
    artifact: &Artifact,
    dest: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let url = reqwest::Url::parse(&artifact.url)
        .map_err(|_| String::from("the update address is not valid"))?;
    if !allowed(&url) {
        return Err(String::from("the update address is not https"));
    }
    let result = fetch(http, url, artifact, dest, &mut progress).await;
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

async fn fetch(
    http: &reqwest::Client,
    url: reqwest::Url,
    artifact: &Artifact,
    dest: &Path,
    progress: &mut impl FnMut(u64, u64),
) -> Result<(), String> {
    let response = http
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("the download failed: {error}"))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|error| format!("{}: {error}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut received = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("the download failed: {error}"))?;
        received += chunk.len() as u64;
        if received > artifact.size {
            return Err(String::from("the download is larger than announced"));
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .map_err(|error| format!("{}: {error}", dest.display()))?;
        progress(received, artifact.size);
    }
    if received != artifact.size {
        return Err(String::from("the download ended early"));
    }
    if !hex::encode(hasher.finalize()).eq_ignore_ascii_case(artifact.sha256.trim()) {
        return Err(String::from(
            "the download does not match its checksum and was discarded",
        ));
    }
    file.sync_all()
        .map_err(|error| format!("{}: {error}", dest.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_is_accepted_outside_tests() {
        let url = |text: &str| reqwest::Url::parse(text).unwrap();
        assert!(allowed(&url("https://cryo.znxr.dev/x")));
        assert!(!allowed(&url("file:///etc/passwd")));
        assert!(!allowed(&url("ftp://example.test/x")));
        if std::env::var_os("CRYO_UPDATE_MANIFEST_URL").is_none() {
            assert!(!allowed(&url("http://127.0.0.1/x")));
        }
    }
}
