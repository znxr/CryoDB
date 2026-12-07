use std::ffi::OsString;
use std::path::PathBuf;

pub const CONFIG_DIR_ENV: &str = "CRYO_CONFIG_DIR";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Platform {
    Linux,
    MacOs,
    Windows,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

pub fn config_dir() -> Option<PathBuf> {
    resolve_config_dir(Platform::current(), |key| std::env::var_os(key))
}

pub fn resolve_config_dir(
    platform: Platform,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    let var = |key: &str| {
        env(key)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = var(CONFIG_DIR_ENV) {
        return Some(dir);
    }
    if let Some(xdg) = var("XDG_CONFIG_HOME") {
        return Some(xdg.join("cryo"));
    }
    match platform {
        Platform::Linux => var("HOME").map(|home| home.join(".config").join("cryo")),
        Platform::MacOs => var("HOME").map(|home| {
            home.join("Library")
                .join("Application Support")
                .join("Cryo")
        }),
        Platform::Windows => var("APPDATA")
            .map(|appdata| appdata.join("Cryo"))
            .or_else(|| {
                var("USERPROFILE").map(|home| home.join("AppData").join("Roaming").join("Cryo"))
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), OsString::from(value)))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn explicit_override_wins_everywhere() {
        let vars = env(&[
            (CONFIG_DIR_ENV, "/custom"),
            ("XDG_CONFIG_HOME", "/xdg"),
            ("HOME", "/home/me"),
        ]);
        for platform in [Platform::Linux, Platform::MacOs, Platform::Windows] {
            assert_eq!(
                resolve_config_dir(platform, &vars),
                Some(PathBuf::from("/custom"))
            );
        }
    }

    #[test]
    fn xdg_precedes_platform_default() {
        let vars = env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/me")]);
        assert_eq!(
            resolve_config_dir(Platform::MacOs, &vars),
            Some(PathBuf::from("/xdg/cryo"))
        );
    }

    #[test]
    fn empty_values_are_ignored() {
        let vars = env(&[(CONFIG_DIR_ENV, ""), ("HOME", "/home/me")]);
        assert_eq!(
            resolve_config_dir(Platform::Linux, &vars),
            Some(PathBuf::from("/home/me/.config/cryo"))
        );
    }

    #[test]
    fn platform_defaults() {
        let vars = env(&[
            ("HOME", "/Users/me"),
            ("APPDATA", "C:/Users/me/AppData/Roaming"),
        ]);
        assert_eq!(
            resolve_config_dir(Platform::MacOs, &vars),
            Some(PathBuf::from("/Users/me/Library/Application Support/Cryo"))
        );
        assert_eq!(
            resolve_config_dir(Platform::Windows, &vars),
            Some(PathBuf::from("C:/Users/me/AppData/Roaming").join("Cryo"))
        );
        assert_eq!(resolve_config_dir(Platform::Linux, env(&[])), None);
    }
}
