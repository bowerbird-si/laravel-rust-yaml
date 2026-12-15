//! Application-scoped YAML service configured from [`crate::YamlConfig`].

use std::path::Path;

use laravel_rust_yaml_core::{
    ConstantResolver, DumpError, DumpFlags, Dumper, LintOptions, Linter, ParseError, ParseFlags, Parser,
    YamlValue,
};

use crate::config::{ConfigError, YamlConfig};

/// Configured YAML parser, dumper, and linter service bound into the Laravel container.
///
/// ```
/// use laravel_rust_yaml::{YamlConfig, YamlService};
///
/// let service = YamlService::new(YamlConfig::default())?;
/// let value = service.parse("host: app.example.test\nport: 443\n")?;
/// let dumped = service.dump(&value)?;
/// assert!(dumped.contains("host: app.example.test"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct YamlService {
    config: YamlConfig,
    constants: ConstantResolver,
}

impl YamlService {
    /// Creates a new [`YamlService`] after validating `config`.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] if any setting in `config` is invalid.
    pub fn new(config: YamlConfig) -> Result<Self, ConfigError> {
        config.validate()?;
        Ok(Self {
            config,
            constants: ConstantResolver::new(),
        })
    }

    /// Attaches an explicit [`ConstantResolver`] allowlist for `!php/const` and `!php/enum`
    /// resolution when [`ParseFlags::CONSTANT`] is passed.
    #[must_use]
    pub fn with_constants(mut self, constants: ConstantResolver) -> Self {
        self.constants = constants;
        self
    }

    /// Returns the validated [`YamlConfig`].
    #[must_use]
    pub const fn config(&self) -> &YamlConfig {
        &self.config
    }

    /// Builds a [`Parser`] pre-configured with this service's limits and constants.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if limits fail validation.
    pub fn parser(&self) -> Result<Parser, ParseError> {
        Ok(Parser::with_limits(self.config.parser_limits())?.with_constants(self.constants.clone()))
    }

    /// Builds a [`Dumper`] pre-configured with `config.default_indent`.
    ///
    /// # Errors
    ///
    /// Returns [`DumpError`] if indentation is invalid.
    pub fn dumper(&self) -> Result<Dumper, DumpError> {
        Dumper::new(self.config.default_indent)
    }

    /// Parses a YAML string using the service's default flags and limits.
    ///
    /// PHP equivalent: `Yaml::parse()`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if parsing fails or limits are exceeded.
    pub fn parse(&self, input: &str) -> Result<YamlValue, ParseError> {
        self.parse_with_flags(input, self.config.default_parse_flags())
    }

    /// Parses a YAML string with explicit [`ParseFlags`] under the service's configured limits.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if parsing fails or limits are exceeded.
    pub fn parse_with_flags(&self, input: &str, flags: ParseFlags) -> Result<YamlValue, ParseError> {
        self.parser()?.parse(input, flags)
    }

    /// Reads and parses a YAML file using the service's default flags and limits.
    ///
    /// PHP equivalent: `Yaml::parseFile()`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if the file cannot be read or contains invalid YAML.
    pub fn parse_file(&self, path: impl AsRef<Path>) -> Result<YamlValue, ParseError> {
        self.parse_file_with_flags(path, self.config.default_parse_flags())
    }

    /// Reads and parses a YAML file with explicit [`ParseFlags`] under the service's limits.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if the file cannot be read or contains invalid YAML.
    pub fn parse_file_with_flags(
        &self,
        path: impl AsRef<Path>,
        flags: ParseFlags,
    ) -> Result<YamlValue, ParseError> {
        self.parser()?.parse_file(path, flags)
    }

    /// Dumps a [`YamlValue`] using the service's default inline depth and indentation.
    ///
    /// PHP equivalent: `Yaml::dump()`.
    ///
    /// # Errors
    ///
    /// Returns [`DumpError`] if dumping fails.
    pub fn dump(&self, value: &YamlValue) -> Result<String, DumpError> {
        self.dump_with_options(
            value,
            self.config.default_inline,
            self.config.default_indent,
            DumpFlags::NONE,
        )
    }

    /// Dumps a [`YamlValue`] with explicit inline depth, indentation, and [`DumpFlags`].
    ///
    /// # Errors
    ///
    /// Returns [`DumpError`] if indentation or flags are invalid or dumping fails.
    pub fn dump_with_options(
        &self,
        value: &YamlValue,
        inline: i32,
        indent: i32,
        flags: DumpFlags,
    ) -> Result<String, DumpError> {
        Dumper::new(indent)?.dump(value, inline, 0, flags)
    }

    /// Builds a [`Linter`] inheriting this service's configured parser limits.
    #[must_use]
    pub fn linter(&self, mut options: LintOptions) -> Linter {
        options.limits = self.config.parser_limits();
        Linter::new(options)
    }
}
