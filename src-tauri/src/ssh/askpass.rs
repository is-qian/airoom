use anyhow::{ensure, Context, Result};
use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;
use tokio::process::Command;
use tokio::time::timeout;

const SOCKET_ENV: &str = "AIROOM_SSH_ASKPASS_SOCKET";

pub fn run_askpass_if_requested() {
    if let Some(path) = std::env::var_os(SOCKET_ENV) {
        std::process::exit(i32::from(answer_prompt(Path::new(&path)).is_err()));
    }
}

fn answer_prompt(path: &Path) -> Result<()> {
    let prompt = std::env::args_os().nth(1).unwrap_or_default();
    ensure!(
        std::env::var_os("SSH_ASKPASS_PROMPT").is_none()
            && prompt
                .to_string_lossy()
                .trim_end()
                .ends_with("'s password:"),
        "Unexpected SSH prompt"
    );
    let mut socket = std::os::unix::net::UnixStream::connect(path)?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let parent = rustix::process::getppid().context("Missing parent")?;
    socket.write_all(&parent.as_raw_pid().to_be_bytes())?;
    ensure!(
        std::io::copy(&mut socket, &mut std::io::stdout().lock())? > 0,
        "No password"
    );
    Ok(())
}

pub struct Askpass<'a> {
    listener: UnixListener,
    password: &'a str,
}

impl<'a> Askpass<'a> {
    pub fn bind(dir: &Path, password: &'a str) -> Result<Self> {
        ensure!(
            !password.is_empty() && !password.contains(['\r', '\n', '\0']),
            "Invalid SSH password"
        );
        Ok(Self {
            listener: UnixListener::bind(dir.join("ask.sock"))?,
            password,
        })
    }

    pub fn configure(&self, cmd: &mut Command) -> Result<()> {
        cmd.args([
            "-oBatchMode=no",
            "-oPreferredAuthentications=password",
            "-oPasswordAuthentication=yes",
            "-oNumberOfPasswordPrompts=1",
            "-oLogLevel=ERROR",
        ])
        .env("SSH_ASKPASS", std::env::current_exe()?)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env(
            SOCKET_ENV,
            self.listener
                .local_addr()?
                .as_pathname()
                .context("Missing askpass socket path")?,
        );
        Ok(())
    }

    async fn respond(&self, pid: u32) -> Result<()> {
        loop {
            let (mut stream, _) = self.listener.accept().await?;
            // ProxyJump also inherits SSH_ASKPASS. Only answer the destination ssh process.
            if matches!(timeout(Duration::from_secs(2), stream.read_u32()).await, Ok(Ok(parent)) if parent == pid)
            {
                stream.write_all(self.password.as_bytes()).await?;
                return Ok(());
            }
        }
    }
}

pub async fn during_auth<T>(
    askpass: Option<&Askpass<'_>>,
    pid: u32,
    operation: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::pin!(operation);
    if let Some(askpass) = askpass {
        tokio::select! {
            result = &mut operation => return result,
            result = askpass.respond(pid) => result?,
        }
    }
    operation.await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixStream;

    #[tokio::test]
    async fn only_the_destination_prompt_receives_the_password() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let password = format!(" {:?} ", std::time::Instant::now());
        let askpass = Askpass::bind(dir.path(), &password)?;
        let path = dir.path().join("ask.sock");
        let request = async |parent| {
            let mut stream = UnixStream::connect(&path).await?;
            stream.write_u32(parent).await?;
            let mut response = String::new();
            stream.read_to_string(&mut response).await?;
            Ok::<_, anyhow::Error>(response)
        };
        let operation = async {
            assert!(request(41).await?.is_empty());
            assert_eq!(request(42).await?, password);
            Ok(())
        };
        timeout(
            Duration::from_secs(2),
            during_auth(Some(&askpass), 42, operation),
        )
        .await?
    }

    #[tokio::test]
    async fn rejects_empty_or_multiline_passwords() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for invalid in ["", "a\nb", "a\rb", "a\0b"] {
            assert!(Askpass::bind(dir.path(), invalid).is_err());
        }
        Ok(())
    }
}
