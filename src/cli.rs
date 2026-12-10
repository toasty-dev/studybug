use crate::config::{self, ApiKind, Config, Secrets};
use crate::llm::LlmClient;
use crate::mcp::McpToolbox;
use crate::tui::{StartOptions, expand_tilde};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "studybug",
    version,
    about = "Pretest, plan, teach, and practice a subject in the terminal."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Open the terminal interface.
    Tui,
    /// Open the terminal interface with one or more lesson files attached.
    Import {
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
        #[arg(long)]
        subject: Option<String>,
        #[arg(long)]
        goal: Option<String>,
    },
    /// List tools from configured MCP servers, optionally calling one.
    McpTest {
        /// Only use this MCP server name.
        #[arg(long)]
        name: Option<String>,
        /// Exposed tool name to call, as printed by the listing.
        #[arg(long)]
        call: Option<String>,
        /// JSON object of arguments for --call.
        #[arg(long, default_value = "{}")]
        args: String,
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
            paths,
            subject,
            goal,
        } => {
            let paths = paths
                .into_iter()
                .map(|path| expand_tilde(&path.display().to_string()))
                .collect::<Vec<_>>();
            for path in &paths {
                crate::import::read_lesson_file(path).with_context(|| {
                    format!("the lesson file {} could not be read", path.display())
                })?;
            }
            crate::tui::run(StartOptions {
                import_paths: paths,
                subject,
                goal,
            })
            .await
        }
        Commands::McpTest { name, call, args } => mcp_test(name, call, args).await,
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

async fn mcp_test(name: Option<String>, call: Option<String>, args: String) -> Result<()> {
    let paths = config::paths()?;
    let config = Config::load(&paths)?;
    let servers: Vec<_> = config
        .enabled_mcp()
        .into_iter()
        .filter(|server| {
            name.as_ref()
                .is_none_or(|wanted| server.name.eq_ignore_ascii_case(wanted))
        })
        .collect();
    if servers.is_empty() {
        bail!("no enabled MCP servers matched");
    }
    let mut toolbox = McpToolbox::connect(&servers).await;
    for warning in &toolbox.warnings {
        eprintln!("warning: {warning}");
    }
    let tools = toolbox.tools();
    if tools.is_empty() {
        bail!("the MCP server exposed no tools");
    }
    println!("MCP tools:");
    for tool in &tools {
        println!("  {}  {}", tool.name, tool.description);
    }
    let Some(requested) = call else {
        return Ok(());
    };
    let arguments: serde_json::Value =
        serde_json::from_str(&args).context("--args must be a JSON object")?;
    if !arguments.is_object() {
        bail!("--args must be a JSON object");
    }
    let exposed = tools
        .iter()
        .find(|tool| tool.name == requested)
        .or_else(|| {
            tools
                .iter()
                .find(|tool| tool.name.ends_with(&format!("_{requested}")))
        })
        .map_or(requested.clone(), |tool| tool.name.clone());
    println!("calling {exposed} with {arguments}");
    let result = toolbox.call(&exposed, arguments).await?;
    println!("{result}");
    Ok(())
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
                "api_style   {}",
                match provider.kind {
                    ApiKind::Openai => "openai",
                    ApiKind::Anthropic => "anthropic",
                }
            );
            println!("thinking    {}", provider.thinking);
            println!(
                "effort      {}",
                if provider.effort.trim().is_empty() {
                    "auto"
                } else {
                    &provider.effort
                }
            );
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
            } else if !provider.api_key_file.trim().is_empty() {
                "key file"
            } else if secrets.has_key(&config.provider) {
                "secrets.toml"
            } else {
                "(none)"
            };
            println!("api_key     {key_source}");
            if !provider.api_key_file.trim().is_empty() {
                println!("key_file    {}", provider.api_key_file);
            }
        }
        None => println!("provider    (not configured)"),
    }
    let images = if std::env::var("KITTY_PID").is_ok()
        || std::env::var("KITTY_WINDOW_ID").is_ok()
        || std::env::var("KITTY_INSTALLATION_DIR").is_ok()
    {
        "kitty"
    } else if std::env::var("TERM_PROGRAM")
        .is_ok_and(|value| value.eq_ignore_ascii_case("iTerm.app"))
        || std::env::var("LC_TERMINAL").is_ok_and(|value| value.eq_ignore_ascii_case("iTerm2"))
    {
        "iterm2"
    } else {
        "text fallback"
    };
    println!("diagrams    {images}");
    println!(
        "dictation   {}{}",
        if config.dictation.enabled {
            "on"
        } else {
            "off"
        },
        if config.dictation.enabled {
            format!(
                " · model {} · {}",
                config.dictation.model, config.dictation.command
            )
        } else {
            String::new()
        }
    );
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
    for (name, command) in [
        ("pdftotext", "pdftotext"),
        ("unzip", "unzip"),
        ("libreoffice", "libreoffice"),
        ("tesseract", "tesseract"),
        ("phonon", "phonon"),
        ("fermion", "fermion"),
    ] {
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
                paths,
                subject,
                goal,
            }) => {
                assert_eq!(paths, vec![PathBuf::from("lesson.md")]);
                assert_eq!(subject.as_deref(), Some("Math"));
                assert!(goal.is_none());
            }
            _ => panic!("wrong command"),
        }
        assert!(Cli::try_parse_from(["studybug", "doctor", "--live"]).is_ok());
        assert!(Cli::try_parse_from(["studybug", "mcp-test", "--call", "web_search"]).is_ok());
    }
}
