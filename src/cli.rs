use crate::config::{self, Config, Secrets};
use crate::llm::LlmClient;
use crate::tui::{StartOptions, expand_tilde};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "studybug",
    version,
    about = "Measure, plan, teach, and practise a subject in the terminal."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Open the terminal interface.
    Tui,
    /// Open the terminal interface with an existing lesson file selected.
    Import {
        path: PathBuf,
        #[arg(long)]
        subject: Option<String>,
        #[arg(long)]
        goal: Option<String>,
    },
    /// Print configuration and provider status.
    Doctor {
        /// Also send a small request to the configured provider.
        #[arg(long)]
        live: bool,
    },
    /// Print the config, secrets, and workspace paths.
    Config,
}

pub fn main() {
    let cli = Cli::parse();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("studybug: could not start the async runtime: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = runtime.block_on(run(cli)) {
        eprintln!("studybug: {error:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    match cli.command.unwrap_or(Commands::Tui) {
        Commands::Tui => crate::tui::run(StartOptions::default()).await,
        Commands::Import {
            path,
            subject,
            goal,
        } => {
            let path = expand_tilde(&path.display().to_string());
            crate::import::read_lesson_file(&path)
                .context("the selected lesson file could not be read")?;
            crate::tui::run(StartOptions {
                import_path: Some(path),
                subject,
                goal,
            })
            .await
        }
        Commands::Doctor { live } => doctor(live).await,
        Commands::Config => {
            let paths = config::paths()?;
            let config = Config::load(&paths)?;
            println!("config   {}", paths.config_file.display());
            println!("secrets  {}", paths.secrets_file.display());
            println!("workspace {}", config.workspace.display());
            Ok(())
        }
    }
}

async fn doctor(live: bool) -> Result<()> {
    let paths = config::paths()?;
    let config = Config::load(&paths)?;
    let secrets = Secrets::load(&paths)?;
    println!("studybug {}", env!("CARGO_PKG_VERSION"));
    println!("config      {}", paths.config_file.display());
    println!("secrets     {}", paths.secrets_file.display());
    println!("workspace   {}", config.workspace.display());
    println!("provider    {}", config.provider);
    match config.active() {
        Some(provider) => {
            println!(
                "base_url    {}",
                if provider.base_url.is_empty() {
                    "(not set)"
                } else {
                    &provider.base_url
                }
            );
            println!(
                "model       {}",
                if provider.model.is_empty() {
                    "(not set)"
                } else {
                    &provider.model
                }
            );
            let env_key = if provider.api_key_env.trim().is_empty() {
                None
            } else {
                std::env::var(provider.api_key_env.trim())
                    .ok()
                    .map(|_| provider.api_key_env.trim())
            };
            let key_source = if std::env::var("STUDYBUG_API_KEY").is_ok() {
                "STUDYBUG_API_KEY"
            } else if let Some(env) = env_key {
                env
            } else if secrets.has_key(&config.provider) {
                "secrets.toml"
            } else {
                "(none)"
            };
            println!("api_key     {key_source}");
        }
        None => println!("provider    (not configured)"),
    }
    let mcp = config.enabled_mcp();
    println!(
        "mcp         {} enabled{}",
        mcp.len(),
        if mcp.is_empty() {
            String::new()
        } else {
            format!(
                ": {}",
                mcp.iter()
                    .map(|server| server.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    );
    for (name, command) in [("pdftotext", "pdftotext"), ("unzip", "unzip")] {
        let available = std::process::Command::new(command)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok();
        println!(
            "{name:<11} {}",
            if available { "available" } else { "not found" }
        );
    }
    if live {
        let resolved = config.resolve_provider(&secrets)?;
        let client = LlmClient::new(resolved)?;
        match client.ping().await {
            Ok(reply) => println!("provider test OK: {reply}"),
            Err(error) => {
                println!("provider test FAILED: {error:#}");
                bail!("provider test failed");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_and_subcommands() {
        assert!(Cli::try_parse_from(["studybug"]).is_ok());
        let cli =
            Cli::try_parse_from(["studybug", "import", "lesson.md", "--subject", "Math"]).unwrap();
        match cli.command {
            Some(Commands::Import {
                path,
                subject,
                goal,
            }) => {
                assert_eq!(path, PathBuf::from("lesson.md"));
                assert_eq!(subject.as_deref(), Some("Math"));
                assert!(goal.is_none());
            }
            _ => panic!("wrong command"),
        }
        assert!(Cli::try_parse_from(["studybug", "doctor", "--live"]).is_ok());
    }
}
