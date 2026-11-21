#![cfg(target_os = "linux")]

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

fn update(target: &Path, artifact: &Artifact) -> Result<(), String> {
    let install = Install::AppImage(target.to_path_buf());
    let prepared = updater::install::prepare(&install)?;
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
    prepared.stage()?.launch(Duration::from_secs(90))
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
#[ignore = "needs CRYO_E2E_DIR, CRYO_E2E_BASE, a display and a served AppImage"]
fn a_real_appimage_updates_itself_and_rolls_back_a_broken_one() {
    let dir = env_path("CRYO_E2E_DIR");
    let base = std::env::var("CRYO_E2E_BASE").unwrap();
    let served = env_path("CRYO_E2E_SERVED");
    let target = dir.join("Cryo.AppImage");

    let good = served.join("Cryo-new.AppImage");
    update(&target, &artifact(&base, &good)).unwrap();
    assert_eq!(sha256(&target), sha256(&good));
    assert!(leftovers(&dir).is_empty());

    let before = sha256(&target);
    let broken = served.join("broken.AppImage");
    let error = update(&target, &artifact(&base, &broken)).unwrap_err();
    assert!(error.contains("put back"), "{error}");
    assert_eq!(sha256(&target), before);
    assert!(leftovers(&dir).is_empty());

    let mut tampered = artifact(&base, &good);
    tampered.sha256 = "0".repeat(64);
    assert!(update(&target, &tampered).is_err());
    assert_eq!(sha256(&target), before);
    assert!(leftovers(&dir).is_empty());
}
