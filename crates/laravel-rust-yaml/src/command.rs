//! The `yaml:lint` console command.
//!
//! PHP equivalent: `Symfony\Component\Yaml\Command\LintCommand` (`lint:yaml`).

use std::io::Read as _;

use laravel::console::{Console, clap, command};
use laravel::container::Inject;
use laravel_rust_yaml_core::{LintFormat, LintOptions, LintReport, YamlError};

use crate::service::YamlService;

/// Lint YAML files, directories, or stdin and report syntax or local JSON Schema errors.
///
/// PHP equivalent: `Symfony\Component\Yaml\Command\LintCommand` (`lint:yaml`).
#[derive(Debug, Clone, clap::Parser)]
#[command(
    name = "yaml:lint",
    about = "Lint YAML files and report syntax or JSON Schema errors"
)]
pub struct YamlLintCommand {
    /// Files, directories, or `-` to read YAML from stdin.
    pub filenames: Vec<String>,

    /// Output format: `txt`, `json`, `github`, or `gitlab`.
    #[arg(long = "format")]
    pub format: Option<String>,

    /// File path(s) to exclude when linting directories.
    #[arg(long = "exclude")]
    pub exclude: Vec<String>,

    /// Allow custom `!tag` values (`Yaml::PARSE_CUSTOM_TAGS`).
    #[arg(long = "parse-tags")]
    pub parse_tags: bool,

    /// Fail when a declared schema cannot be loaded locally.
    #[arg(long = "check-schema")]
    pub check_schema: bool,

    /// Skip JSON Schema validation and check YAML syntax only.
    #[arg(long = "no-check-schema")]
    pub no_check_schema: bool,

    /// Local JSON Schema file to validate all linted files against.
    #[arg(long = "schema")]
    pub schema: Option<String>,
}

impl YamlLintCommand {
    /// Executes the lint command using an optional in-memory stdin payload (useful in tests and
    /// programmatic invocations), returning `(exit_code, formatted_output)`.
    ///
    /// # Errors
    ///
    /// Returns [`YamlError`] when arguments, format, or file paths are invalid.
    pub fn run_with_stdin(
        &self,
        service: &YamlService,
        stdin_override: Option<&str>,
        verbose: bool,
    ) -> Result<(u8, String), YamlError> {
        if self.check_schema && self.no_check_schema {
            return Err(YamlError::Io(
                "The \"--check-schema\" option cannot be used with \"--no-check-schema\".".to_owned(),
            ));
        }

        let check_schema = !self.no_check_schema;
        let require_schema = self.schema.is_some() || self.check_schema;

        let format = match &self.format {
            Some(f) => LintFormat::parse(f)?,
            None => {
                if std::env::var_os("GITHUB_ACTIONS").is_some() {
                    LintFormat::Github
                } else {
                    LintFormat::Txt
                }
            }
        };

        let mut opts = LintOptions::default();
        opts.parse_tags = self.parse_tags;
        opts.check_schema = check_schema;
        opts.require_schema = require_schema;
        opts.schema = self.schema.clone();
        opts.excludes = self.exclude.clone();
        opts.display_correct_files = verbose;
        opts.base_dir = std::env::current_dir()
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        opts.validate()?;

        let linter = service.linter(opts);

        let report = if self.filenames.len() == 1 && self.filenames[0] == "-" {
            let content = match stdin_override {
                Some(s) => s.to_owned(),
                None => {
                    let mut buf = String::new();
                    std::io::stdin()
                        .read_to_string(&mut buf)
                        .map_err(|e| YamlError::Io(e.to_string()))?;
                    buf
                }
            };
            LintReport {
                files: vec![linter.lint_str(&content, None)?],
            }
        } else if self.filenames.is_empty() {
            return Err(YamlError::Io(
                "Please provide a filename or pipe file content to STDIN.".to_owned(),
            ));
        } else {
            linter.lint_paths(&self.filenames)?
        };

        let output = linter.format_report(&report, format)?;
        Ok((report.exit_code(), output))
    }
}

#[command]
impl YamlLintCommand {
    async fn handle(self, console: &mut Console, service: Inject<YamlService>) -> laravel::Result<u8> {
        let verbose = console.is_verbose();
        match self.run_with_stdin(&service, None, verbose) {
            Ok((code, output)) => {
                if code == 0 {
                    console.info(output.trim_end_matches('\n'));
                } else {
                    console.error(output.trim_end_matches('\n'));
                }
                Ok(code)
            }
            Err(err) => {
                console.error(err.to_string());
                Ok(1)
            }
        }
    }
}
