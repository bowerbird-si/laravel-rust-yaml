//! Configuration section for `laravel-rust-yaml`.

use laravel::config::{Env, Section};
use laravel_rust_yaml_core::{ParseFlags, ParserLimits};

/// Error returned when [`YamlConfig`] contains invalid settings or environment values.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
#[error("{0}")]
pub struct ConfigError(String);

impl ConfigError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// Typed Laravel configuration section controlling default YAML parser limits, flags, and dumper
/// formatting.
///
/// ```
/// use laravel_rust_yaml::YamlConfig;
///
/// let config = YamlConfig::default();
/// config.validate()?;
/// assert_eq!(config.max_nesting_level, 128);
/// assert_eq!(config.max_nested_bytes, 128 * 1024 * 1024);
/// assert_eq!(config.max_aliased_bytes, 64 * 1024 * 1024);
/// assert_eq!(config.parser_limits().max_aliased_bytes, 64 * 1024 * 1024);
/// # Ok::<(), laravel_rust_yaml::ConfigError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Section)]
#[non_exhaustive]
pub struct YamlConfig {
    /// Maximum nesting depth for YAML blocks and flow collections (`YAML_MAX_NESTING_LEVEL`,
    /// default `128`).
    #[env(with = read_max_nesting_level, default = ParserLimits::DEFAULT_MAX_NESTING_LEVEL)]
    pub max_nesting_level: usize,
    /// Maximum collection aliases resolved per document (`YAML_MAX_ALIASES_FOR_COLLECTIONS`,
    /// default `128`).
    #[env(with = read_max_aliases, default = ParserLimits::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS)]
    pub max_aliases_for_collections: usize,
    /// Maximum cumulative nodes expanded by collection aliases (`YAML_MAX_ALIASED_NODES`,
    /// default `100000`).
    #[env(with = read_max_aliased_nodes, default = ParserLimits::DEFAULT_MAX_ALIASED_NODES)]
    pub max_aliased_nodes: usize,
    /// Maximum total parsed nodes per document (`YAML_MAX_NODES`, default `250000`).
    #[env(with = read_max_nodes, default = ParserLimits::DEFAULT_MAX_NODES)]
    pub max_nodes: usize,
    /// Maximum input size in bytes (`YAML_MAX_INPUT_BYTES`, default `16777216` / 16 MiB).
    #[env(with = read_max_input_bytes, default = ParserLimits::DEFAULT_MAX_INPUT_BYTES)]
    pub max_input_bytes: usize,
    /// Maximum total size of the nested block texts the parser builds while descending into
    /// nested collections, each line counting as 64 bytes (`YAML_MAX_NESTED_BYTES`, default
    /// `134217728` / 128 MiB).
    #[env(with = read_max_nested_bytes, default = ParserLimits::DEFAULT_MAX_NESTED_BYTES)]
    pub max_nested_bytes: usize,
    /// Maximum total size of the values copied when aliases are resolved (`YAML_MAX_ALIASED_BYTES`,
    /// default `67108864` / 64 MiB).
    #[env(with = read_max_aliased_bytes, default = ParserLimits::DEFAULT_MAX_ALIASED_BYTES)]
    pub max_aliased_bytes: usize,
    /// Default indentation width in spaces when dumping (`YAML_DUMP_INDENT`, default `4`).
    #[env(with = read_default_indent, default = 4)]
    pub default_indent: i32,
    /// Default inline depth threshold when dumping (`YAML_DUMP_INLINE`, default `2`).
    #[env(with = read_default_inline, default = 2)]
    pub default_inline: i32,
    /// Enable [`ParseFlags::CUSTOM_TAGS`] by default (`YAML_PARSE_CUSTOM_TAGS`, default `false`).
    #[env("YAML_PARSE_CUSTOM_TAGS", default = false)]
    pub parse_custom_tags: bool,
    /// Enable [`ParseFlags::DATETIME`] by default (`YAML_PARSE_DATETIME`, default `false`).
    #[env("YAML_PARSE_DATETIME", default = false)]
    pub parse_datetime: bool,
    /// Enable [`ParseFlags::OBJECT_FOR_MAP`] by default (`YAML_PARSE_OBJECT_FOR_MAP`, default
    /// `false`).
    #[env("YAML_PARSE_OBJECT_FOR_MAP", default = false)]
    pub parse_object_for_map: bool,
    /// Enable [`ParseFlags::EXCEPTION_ON_ALIAS`] by default (`YAML_PARSE_EXCEPTION_ON_ALIAS`,
    /// default `false`).
    #[env("YAML_PARSE_EXCEPTION_ON_ALIAS", default = false)]
    pub parse_exception_on_alias: bool,
    #[env(with = read_env_error)]
    env_error: Option<ConfigError>,
}

impl YamlConfig {
    /// Validates all configured limits and dumper defaults.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] when any environment override was malformed, `max_nesting_level` is
    /// `0`, `max_nodes`, `max_input_bytes`, `max_nested_bytes` or `max_aliased_bytes` is `0`, or
    /// `default_indent < 1`.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(ref err) = self.env_error {
            return Err(err.clone());
        }
        if self.max_nesting_level < 1 {
            return Err(ConfigError::new("YAML_MAX_NESTING_LEVEL must be greater than 0."));
        }
        if self.max_nodes < 1 {
            return Err(ConfigError::new("YAML_MAX_NODES must be greater than 0."));
        }
        if self.max_input_bytes < 1 {
            return Err(ConfigError::new("YAML_MAX_INPUT_BYTES must be greater than 0."));
        }
        if self.max_nested_bytes < 1 {
            return Err(ConfigError::new("YAML_MAX_NESTED_BYTES must be greater than 0."));
        }
        if self.max_aliased_bytes < 1 {
            return Err(ConfigError::new("YAML_MAX_ALIASED_BYTES must be greater than 0."));
        }
        if self.default_indent < 1 {
            return Err(ConfigError::new("YAML_DUMP_INDENT must be greater than 0."));
        }
        Ok(())
    }

    /// Converts the configured limits into a core [`ParserLimits`].
    #[must_use]
    pub const fn parser_limits(&self) -> ParserLimits {
        ParserLimits::new()
            .with_max_nesting_level(self.max_nesting_level)
            .with_max_aliases_for_collections(self.max_aliases_for_collections)
            .with_max_aliased_nodes(self.max_aliased_nodes)
            .with_max_nodes(self.max_nodes)
            .with_max_input_bytes(self.max_input_bytes)
            .with_max_nested_bytes(self.max_nested_bytes)
            .with_max_aliased_bytes(self.max_aliased_bytes)
    }

    /// Builds the default [`ParseFlags`] configured on this section.
    #[must_use]
    pub const fn default_parse_flags(&self) -> ParseFlags {
        let mut flags = ParseFlags::NONE;
        if self.parse_custom_tags {
            flags = flags.union(ParseFlags::CUSTOM_TAGS);
        }
        if self.parse_datetime {
            flags = flags.union(ParseFlags::DATETIME);
        }
        if self.parse_object_for_map {
            flags = flags.union(ParseFlags::OBJECT_FOR_MAP);
        }
        if self.parse_exception_on_alias {
            flags = flags.union(ParseFlags::EXCEPTION_ON_ALIAS);
        }
        flags
    }
}

fn read_max_nesting_level(env: &Env) -> Option<usize> {
    env.get::<usize>("YAML_MAX_NESTING_LEVEL")
}

fn read_max_aliases(env: &Env) -> Option<usize> {
    env.get::<usize>("YAML_MAX_ALIASES_FOR_COLLECTIONS")
}

fn read_max_aliased_nodes(env: &Env) -> Option<usize> {
    env.get::<usize>("YAML_MAX_ALIASED_NODES")
}

fn read_max_nodes(env: &Env) -> Option<usize> {
    env.get::<usize>("YAML_MAX_NODES")
}

fn read_max_input_bytes(env: &Env) -> Option<usize> {
    env.get::<usize>("YAML_MAX_INPUT_BYTES")
}

fn read_max_nested_bytes(env: &Env) -> Option<usize> {
    env.get::<usize>("YAML_MAX_NESTED_BYTES")
}

fn read_max_aliased_bytes(env: &Env) -> Option<usize> {
    env.get::<usize>("YAML_MAX_ALIASED_BYTES")
}

fn read_default_indent(env: &Env) -> Option<i32> {
    env.get::<i32>("YAML_DUMP_INDENT")
}

fn read_default_inline(env: &Env) -> Option<i32> {
    env.get::<i32>("YAML_DUMP_INLINE")
}

fn read_env_error(env: &Env) -> Option<ConfigError> {
    for key in [
        "YAML_MAX_NESTING_LEVEL",
        "YAML_MAX_ALIASES_FOR_COLLECTIONS",
        "YAML_MAX_ALIASED_NODES",
        "YAML_MAX_NODES",
        "YAML_MAX_INPUT_BYTES",
        "YAML_MAX_NESTED_BYTES",
        "YAML_MAX_ALIASED_BYTES",
    ] {
        if let Some(raw) = env.get::<String>(key)
            && !raw.is_empty()
            && raw.parse::<usize>().is_err()
        {
            return Some(ConfigError::new(format!("{key} must be a non-negative integer.")));
        }
    }
    for key in ["YAML_DUMP_INDENT", "YAML_DUMP_INLINE"] {
        if let Some(raw) = env.get::<String>(key)
            && !raw.is_empty()
            && raw.parse::<i32>().is_err()
        {
            return Some(ConfigError::new(format!("{key} must be an integer.")));
        }
    }
    None
}
