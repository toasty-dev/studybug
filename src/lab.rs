use anyhow::{Context, Result, ensure};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::{Duration, timeout};

fn runtime(language: &str) -> Result<(String, &'static str)> {
    let (image, command) = match language {
        "python" | "python3" => ("python:3.13-slim", "python -I -"),
        "javascript" | "js" => ("node:22-slim", "node -"),
        "typescript" | "ts" => (
            "node:22-slim",
            "cat > main.ts && node --experimental-strip-types main.ts",
        ),
        "java" => (
            "eclipse-temurin:17-jdk",
            "cat > Main.java && java Main.java",
        ),
        "c" => ("gcc:14", "gcc -x c - -o main && ./main"),
        "cpp" | "c++" => ("gcc:14", "g++ -std=c++20 -x c++ - -o main && ./main"),
        "rust" => ("rust:1-slim", "rustc --edition=2024 - -o main && ./main"),
        "go" => (
            "golang:1.24",
            "cat > main.go && GOCACHE=/tmp/cache go run main.go",
        ),
        "ruby" => ("ruby:3-slim", "ruby -"),
        "php" => ("php:8-cli", "php"),
        "bash" | "sh" => ("debian:bookworm-slim", "bash -s"),
        "sql" | "sqlite" => (
            "python:3.13-slim",
            r#"python -I -c 'import sqlite3,sys
conn=sqlite3.connect(":memory:")
s=""
for c in sys.stdin.read()+"\n;":
    s+=c
    if c==";" and sqlite3.complete_statement(s):
        for row in conn.execute(s): print(*row,sep="|")
        s=""
if s.strip(): raise ValueError("Incomplete statement")'"#,
        ),
        other => {
            ensure!(
                !other.is_empty()
                    && other.len() <= 32
                    && other
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
                "Use a lowercase language ID for a custom runner"
            );
            return Ok((
                format!("studybug-lab-{other}:latest"),
                "/usr/local/bin/run-lab",
            ));
        }
    };
    Ok((image.to_owned(), command))
}

async fn local_host() -> Result<String> {
    let context = timeout(
        Duration::from_secs(4),
        Command::new("docker")
            .args([
                "context",
                "inspect",
                "--format",
                "{{.Endpoints.docker.Host}}",
            ])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("Docker context lookup timed out")?
    .context("Run requires a local Docker installation")?;
    let host = std::str::from_utf8(&context.stdout)?.trim();
    ensure!(
        context.status.success()
            && (host.starts_with("unix:///") || host.starts_with("npipe:////./pipe/")),
        "Run requires a local Docker socket, not a remote context"
    );
    Ok(host.to_owned())
}

fn docker(host: &str) -> Command {
    let mut command = Command::new("docker");
    command
        .env_remove("DOCKER_CONTEXT")
        .env_remove("DOCKER_HOST")
        .args(["--host", host])
        .kill_on_drop(true);
    command
}

fn sandbox(language: &str, host: &str, name: &str) -> Result<Command> {
    let (image, _) = runtime(language)?;
    let mut command = docker(host);
    command.args([
        "create",
        "--name",
        name,
        "--label",
        &format!("org.studybug.lab={name}"),
        "--pull=never",
        "--network=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--user=65534:65534",
        "--pids-limit=64",
        "--cpus=1",
        "--memory=512m",
        "--memory-swap=512m",
        "--log-driver=none",
        "--tmpfs=/tmp:rw,exec,nosuid,nodev,size=128m,mode=1777",
        "--workdir=/tmp",
        "--env=HOME=/tmp",
        "--entrypoint=sleep",
    ]);
    for proxy in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "ALL_PROXY",
        "FTP_PROXY",
    ] {
        command
            .arg(format!("--env={proxy}="))
            .arg(format!("--env={}=", proxy.to_lowercase()));
    }
    command.args([&image, "900"]);
    Ok(command)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Environment {
    pub language: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Status,
    Start,
    Stop,
    Delete,
    Pull,
}

async fn output(command: &mut Command) -> Result<String> {
    let result = timeout(Duration::from_secs(10), command.output())
        .await
        .context("Docker timed out")??;
    ensure!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
            .chars()
            .filter(|c| !c.is_control())
            .take(400)
            .collect::<String>()
    );
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

static MANAGEMENT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

impl Environment {
    pub fn new(path: &Path, language: &str) -> Self {
        let mut hash = DefaultHasher::new();
        (path, language).hash(&mut hash);
        Self {
            language: language.to_owned(),
            name: format!("studybug-{:016x}", hash.finish()),
        }
    }

    pub fn image(&self) -> Result<String> {
        Ok(runtime(&self.language)?.0)
    }

    async fn container(&self, host: &str) -> Result<Option<(String, String)>> {
        let list = output(docker(host).args([
            "ps",
            "-a",
            "--no-trunc",
            "--filter",
            &format!("label=org.studybug.lab={}", self.name),
            "--format",
            "{{.ID}} {{.Names}} {{.State}}",
        ]))
        .await?;
        for row in list.lines() {
            let fields: Vec<_> = row.split_whitespace().collect();
            if let [id, name, state] = fields.as_slice()
                && *name == self.name
                && id.len() == 64
                && id.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Ok(Some(((*id).to_owned(), (*state).to_owned())));
            }
        }
        Ok(None)
    }

    async fn start(&self, host: &str) -> Result<String> {
        let _guard = MANAGEMENT.lock().await;
        let id = match self.container(host).await? {
            Some((id, state)) if state == "running" => return Ok(id),
            Some((id, _)) => id,
            None => output(&mut sandbox(&self.language, host, &self.name)?)
                .await
                .with_context(|| {
                    format!(
                        "Cannot create {}. Check the local image in Library → Docker",
                        self.language
                    )
                })?,
        };
        ensure!(
            id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid container ID"
        );
        output(docker(host).args(["start", &id])).await?;
        Ok(id)
    }

    pub async fn manage(&self, op: Operation) -> Result<String> {
        let host = local_host().await?;
        if op == Operation::Pull {
            let image = self.image()?;
            ensure!(
                !image.starts_with("studybug-lab-"),
                "Custom images must be installed locally"
            );
            let result = timeout(
                Duration::from_secs(600),
                docker(&host)
                    .args(["pull", &image])
                    .stdout(Stdio::null())
                    .output(),
            )
            .await
            .context("Image download timed out")??;
            ensure!(result.status.success(), "Could not download {image}");
        }
        if matches!(op, Operation::Start | Operation::Pull) {
            self.start(&host).await?;
            return Ok("Running".into());
        }
        let _guard = MANAGEMENT.lock().await;
        let Some((id, state)) = self.container(&host).await? else {
            return Ok("Not created".into());
        };
        match op {
            Operation::Delete => {
                output(docker(&host).args(["rm", "-f", "-v", &id])).await?;
                Ok("Deleted".into())
            }
            Operation::Stop if state == "running" => {
                output(docker(&host).args(["stop", "-t", "0", &id])).await?;
                Ok("Stopped".into())
            }
            _ => Ok(state),
        }
    }

    pub async fn run(&self, source: &str, expected: &str) -> Result<String> {
        ensure!(source.len() <= 65536, "Source exceeds 64 KiB");
        let host = local_host().await?;
        let (_, script) = runtime(&self.language)?;
        let id = self.start(&host).await?;
        let result = execute(&host, &id, script, source, expected).await;
        // Reset scratch files and any child processes before another submission.
        let stopped = output(docker(&host).args(["stop", "-t", "0", &id])).await;
        stopped.context("Cannot confirm the lab stopped. Check Library → Docker")?;
        result
    }
}

async fn execute(
    host: &str,
    id: &str,
    script: &str,
    source: &str,
    expected: &str,
) -> Result<String> {
    let mut child = docker(host)
        .args([
            "exec", "-i", id, "timeout", "-k", "1", "12", "sh", "-c", script,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("Docker is required for Run. No code ran on the host")?;
    let mut input = child.stdin.take().context("missing runner input")?;
    let mut stdout = child.stdout.take().context("missing stdout")?.take(16385);
    let mut stderr = child.stderr.take().context("missing stderr")?.take(16385);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let result = timeout(Duration::from_secs(20), async {
        let write = async move { input.write_all(source.as_bytes()).await };
        let (sent, a, b, status) = tokio::join!(
            write,
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err),
            child.wait()
        );
        ensure!(a? <= 16384 && b? <= 16384, "Output exceeds 16 KiB");
        let status = status?;
        if status.success() {
            sent?;
        }
        Ok::<_, anyhow::Error>(status)
    })
    .await;
    let status = if let Ok(status) = result {
        status?
    } else {
        // Stopping the CLI alone does not stop a container owned by the daemon.
        let _ = child.kill().await;
        anyhow::bail!("Run timed out");
    };
    let text = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect::<String>()
    };
    let output = text(&out);
    let verdict = if !status.success() {
        format!("Run failed ({status})")
    } else if expected.is_empty() {
        "Finished".to_owned()
    } else if String::from_utf8_lossy(&out).trim() == expected.trim() {
        "Output matches".to_owned()
    } else {
        format!("Expected: {expected}")
    };
    Ok(format!("{verdict}\n{}{output}", text(&err)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runner_has_no_model_controlled_flags() {
        let sandbox = |lang: &str| super::sandbox(lang, "unix:///var/run/docker.sock", "test");
        assert!(sandbox("--privileged").is_err());
        assert!(sandbox("foo/bar").is_err());
        let cmd = sandbox("kotlin").unwrap();
        let args: Vec<_> = cmd.as_std().get_args().filter_map(|s| s.to_str()).collect();
        for flag in [
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "studybug-lab-kotlin:latest",
        ] {
            assert!(args.contains(&flag));
        }
    }
    #[tokio::test]
    #[ignore = "requires local Docker with eclipse-temurin:17-jdk"]
    async fn java_smoke() {
        let dir = tempfile::tempdir().unwrap();
        let env = Environment::new(dir.path(), "java");
        assert_eq!(env.manage(Operation::Start).await.unwrap(), "Running");
        assert_eq!(env.manage(Operation::Status).await.unwrap(), "running");
        assert_eq!(env.manage(Operation::Stop).await.unwrap(), "Stopped");
        let result = env
            .run(
                "class Main { public static void main(String[] args) { System.out.println(42); } }",
                "42",
            )
            .await
            .unwrap();
        assert_eq!(env.manage(Operation::Status).await.unwrap(), "exited");
        env.manage(Operation::Delete).await.unwrap();
        assert_eq!(env.manage(Operation::Status).await.unwrap(), "Not created");
        assert!(result.starts_with("Output matches"), "{result}");
    }
}
