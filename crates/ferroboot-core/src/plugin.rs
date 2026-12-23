use async_trait::async_trait;

use crate::{Config, Context, Result};

/// A starter: a unit of auto-configuration, like a Spring Boot starter plus its
/// `@AutoConfiguration` class.
///
/// A plugin reads its own configuration section, then registers components,
/// contributions (routes, health indicators), lifecycle hooks and runners on the [`Context`].
///
/// * It is skipped when `<name>.enabled = false`; override [`enabled`](Plugin::enabled) to change that.
/// * It runs after the plugins named in [`dependencies`](Plugin::dependencies).
#[async_trait]
pub trait Plugin: Send + Sync + 'static {
    /// A unique, short, lowercase name. It is also the configuration prefix.
    fn name(&self) -> &'static str;

    /// Names of plugins that must be built before this one.
    fn dependencies(&self) -> &[&'static str] {
        &[]
    }

    /// Whether the plugin is active for this configuration.
    fn enabled(&self, config: &Config) -> Result<bool> {
        config.get_or(&format!("{}.enabled", self.name()), true)
    }

    /// Registers everything the plugin provides.
    async fn build(&self, ctx: &Context) -> Result<()>;
}
