#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use updater::Install;
use updater::manifest::Artifact;

fn env_path(key: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(key).unwrap_or_else(|| panic!("{key} is not set")))
}

fn sha256(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(std::fs::read(path).unwrap()))
}

fn artifact(base: &str, path: &Path) -> Artifact {
    Artifact {
        url: format!("{base}/{}", path.file_name().unwrap().to_string_lossy()),
        sha256: sha256(path),
        size: std::fs::metadata(path).unwrap().len(),
    }
}

fn update(bundle: &Path, artifact: &Artifact) -> Result<(), String> {
    let prepared = updater::install::prepare(&Install::MacApp(bundle.to_path_buf()))?;
    let http = updater::feed::client("0.0.0").unwrap();
    if let Err(error) = runtime::block_on(updater::download::download(
        &http,
        artifact,
        &prepared.payload,
        |_, _| {},
    )) {
        prepared.discard();
        return Err(error);
    }
    prepared.stage()?.launch(Duration::from_secs(120))
}

fn stamp(bundle: &Path) -> String {
    std::fs::read_to_string(bundle.join("Contents/Resources/stamp")).unwrap_or_default()
}

fn leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(".cryo-update"))
        .collect()
}

#[test]
#[ignore = "needs CRYO_E2E_APP, CRYO_E2E_BASE, CRYO_E2E_SERVED and a GUI session"]
fn a_real_app_bundle_updates_itself_and_rolls_back_a_broken_one() {
    let bundle = env_path("CRYO_E2E_APP");
    let dir = bundle.parent().unwrap().to_path_buf();
    let base = std::env::var("CRYO_E2E_BASE").unwrap();
    let served = env_path("CRYO_E2E_SERVED");

    update(&bundle, &artifact(&base, &served.join("Cryo-new.tar.gz"))).unwrap();
    assert_eq!(stamp(&bundle), "new\n");
    assert!(leftovers(&dir).is_empty());

    let error = update(
        &bundle,
        &artifact(&base, &served.join("Cryo-broken.tar.gz")),
    )
    .unwrap_err();
    assert!(error.contains("put back"), "{error}");
    assert_eq!(stamp(&bundle), "new\n");
    assert!(bundle.join("Contents/MacOS/cryo").is_file());
    assert!(leftovers(&dir).is_empty());

    let mut tampered = artifact(&base, &served.join("Cryo-new.tar.gz"));
    tampered.sha256 = "0".repeat(64);
    assert!(update(&bundle, &tampered).is_err());
    assert_eq!(stamp(&bundle), "new\n");
    assert!(leftovers(&dir).is_empty());
}
