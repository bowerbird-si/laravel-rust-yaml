//! Service provider registering [`crate::YamlConfig`], [`crate::YamlService`], and
//! [`crate::YamlLintCommand`].

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::command::YamlLintCommand;
use crate::config::YamlConfig;
use crate::service::YamlService;

/// Discovers [`YamlConfig`], registers the [`YamlService`] singleton, and adds the `yaml:lint`
/// console command.
///
/// ```
/// use laravel::Application;
/// use laravel_rust_yaml::YamlServiceProvider;
///
/// let _app = Application::configure()
///     .with_providers(|providers| {
///         providers.add(YamlServiceProvider::new());
///     })
///     .create();
/// ```
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct YamlServiceProvider;

impl YamlServiceProvider {
    /// Creates the Laravel service provider.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl ServiceProvider for YamlServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.commands().add::<YamlLintCommand>();
        app.singleton(|app: Container| async move {
            YamlService::new(app.config().section::<YamlConfig>().clone())
                .map_err(|error| laravel::abort_with(500, error.to_string()))
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.resolve::<YamlService>().await?;
        Ok(())
    }
}
