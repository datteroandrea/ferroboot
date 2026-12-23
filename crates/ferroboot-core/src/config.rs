use std::path::{Path, PathBuf};

use figment::providers::{Env, Format, Toml};
use figment::Figment;
use serde::de::DeserializeOwned;

use crate::error::StartupError;
use crate::Result;

/// A typed configuration section bound to a key prefix, the equivalent of Spring's
/// `@ConfigurationProperties`.
///
/// Usually derived:
///
/// ```ignore
/// #[derive(Deserialize, Default, ConfigSection)]
/// #[config(prefix = "todo")]
/// struct TodoSettings { max_items: usize }
/// ```
///
/// A missing section falls back to `Default::default()`; serde's `#[serde(default)]`
/// fills in missing fields.
pub trait ConfigSection: DeserializeOwned + Default {
    /// The dotted key the section is read from, e.g. `"server"` or `"database.pool"`.
    const PREFIX: &'static str;
}

/// Layered application configuration.
///
/// Sources, from lowest to highest precedence:
///
/// 1. `{config_dir}/app.toml`
/// 2. `{config_dir}/app-{profile}.toml`
/// 3. Environment variables prefixed with `APP_`, where `__` separates levels
///    (`APP_SERVER__PORT=9000` sets `server.port`).
/// 4. Programmatic overrides ([`App::config_toml`](crate::App::config_toml)), used mostly by tests.
///
/// The profile comes from [`App::profile`](crate::App::profile), else `FERROBOOT_PROFILE`, else `dev`.
/// The directory comes from `FERROBOOT_CONFIG_DIR`, else `./config`.
#[derive(Clone, Debug)]
pub struct Config {
    figment: Figment,
    profile: String,
}

impl Config {
    /// Loads configuration from the default directory and the given (or ambient) profile.
    pub fn load(profile: Option<&str>, overrides: &[String]) -> Result<Self> {
        let dir = std::env::var("FERROBOOT_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("config"));
        Self::load_from(&dir, profile, overrides)
    }

    /// Loads configuration from an explicit directory.
    pub fn load_from(dir: &Path, profile: Option<&str>, overrides: &[String]) -> Result<Self> {
        let profile = profile
            .map(str::to_owned)
            .or_else(|| std::env::var("FERROBOOT_PROFILE").ok())
            .unwrap_or_else(|| "dev".to_owned());

        let mut figment = Figment::new()
            .merge(Toml::file(dir.join("app.toml")))
            .merge(Toml::file(dir.join(format!("app-{profile}.toml"))))
            .merge(Env::prefixed("APP_").split("__"));
        for toml in overrides {
            figment = figment.merge(Toml::string(toml));
        }
        // Fail fast on malformed files instead of at first access.
        figment.extract::<serde_json::Value>().map_err(|e| {
            StartupError::new(
                format!("The configuration could not be parsed: {e}"),
                format!(
                    "Check the TOML syntax of the files in '{}' and of the APP_* environment variables.",
                    dir.display()
                ),
            )
        })?;
        Ok(Self { figment, profile })
    }

    /// Builds a configuration from a TOML string only. Handy in unit tests.
    pub fn from_toml(toml: &str) -> Result<Self> {
        Ok(Self { figment: Figment::from(Toml::string(toml)), profile: "test".to_owned() })
    }

    /// The active profile, e.g. `dev`, `test` or `prod`.
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// Whether `key` is present.
    pub fn contains(&self, key: &str) -> bool {
        self.figment.find_value(key).is_ok()
    }

    /// Reads a required value.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<T> {
        self.figment.extract_inner(key).map_err(|e| {
            StartupError::new(
                format!("The configuration key '{key}' is missing or invalid: {e}"),
                format!(
                    "Set '{key}' in config/app.toml, in config/app-{}.toml, or as the environment variable APP_{}.",
                    self.profile,
                    key.to_uppercase().replace('.', "__")
                ),
            )
            .into()
        })
    }

    /// Reads a value, or returns `default` when the key is absent. A present but invalid value is an error.
    pub fn get_or<T: DeserializeOwned>(&self, key: &str, default: T) -> Result<T> {
        if self.contains(key) {
            self.get(key)
        } else {
            Ok(default)
        }
    }

    /// Binds a whole [`ConfigSection`].
    pub fn bind<T: ConfigSection>(&self) -> Result<T> {
        self.get_or_else(T::PREFIX, T::default)
    }

    fn get_or_else<T: DeserializeOwned>(&self, key: &str, default: impl FnOnce() -> T) -> Result<T> {
        if self.contains(key) {
            self.get(key)
        } else {
            Ok(default())
        }
    }

    /// The whole configuration tree as JSON (used by the actuator `env` endpoint).
    pub fn to_json(&self) -> serde_json::Value {
        self.figment.extract::<serde_json::Value>().unwrap_or(serde_json::Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize, Default, Debug, PartialEq)]
    #[serde(default)]
    struct Server {
        port: u16,
        host: String,
    }
    impl ConfigSection for Server {
        const PREFIX: &'static str = "server";
    }

    #[test]
    fn profile_file_overrides_base_and_overrides_win() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("app.toml"), "[server]\nport = 1\nhost = \"a\"\n").unwrap();
        std::fs::write(dir.path().join("app-prod.toml"), "[server]\nport = 2\n").unwrap();

        let cfg = Config::load_from(dir.path(), Some("prod"), &[]).unwrap();
        assert_eq!(cfg.bind::<Server>().unwrap(), Server { port: 2, host: "a".into() });

        let cfg = Config::load_from(dir.path(), Some("prod"), &["server.port = 3".into()]).unwrap();
        assert_eq!(cfg.get::<u16>("server.port").unwrap(), 3);
    }

    #[test]
    fn missing_section_uses_default() {
        let cfg = Config::from_toml("").unwrap();
        assert_eq!(cfg.bind::<Server>().unwrap(), Server::default());
        assert!(cfg.get_or("web.enabled", true).unwrap());
        assert!(cfg.get::<u16>("server.port").is_err());
    }
}
