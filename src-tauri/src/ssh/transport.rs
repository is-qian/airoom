use super::askpass::{during_auth, Askpass};
use airoom_core::updater::sha256_hex;
use anyhow::{bail, ensure, Context, Result};
use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::PermissionsExt;
use std::process::Stdio;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

#[derive(Clone, Deserialize, Serialize)]
pub struct Target {
    pub host: String,
    pub port: Option<u16>,
}

impl Target {
    pub fn validate(&self) -> Result<()> {
        let valid = |s: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
        };
        let (user, host) = self.host.split_once('@').unwrap_or(("default", &self.host));
        ensure!(
            valid(user) && valid(host) && self.host.len() <= 300 && self.port != Some(0),
            "Expected an SSH alias or user@host and a valid port"
        );
        Ok(())
    }

    pub fn label(&self) -> String {
        let hash = sha256_hex(format!("{}|{:?}", self.host, self.port).as_bytes());
        format!("ssh-{}", &hash[..24])
    }

    fn command(&self, auth: Option<&Askpass<'_>>) -> Result<Command> {
        let mut cmd = Command::new("ssh");
        cmd.kill_on_drop(true)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .args([
                "-T",
                "-a",
                "-x",
                "-oStrictHostKeyChecking=yes",
                "-oConnectTimeout=12",
                "-oServerAliveInterval=10",
                "-oServerAliveCountMax=3",
                "-oControlPath=none",
                "-oPermitLocalCommand=no",
                "-oExitOnForwardFailure=yes",
            ]);
        if let Some(auth) = auth {
            auth.configure(&mut cmd)?;
        } else {
            cmd.arg("-oBatchMode=yes");
        }
        if let Some(port) = self.port {
            cmd.arg("-p").arg(port.to_string());
        }
        Ok(cmd)
    }

    async fn run(
        &self,
        auth: Option<&Askpass<'_>>,
        script: &str,
        input: Option<&[u8]>,
    ) -> Result<String> {
        let mut cmd = self.command(auth)?;
        cmd.arg("-oClearAllForwardings=yes")
            .arg("--")
            .arg(&self.host)
            .arg(script)
            .stdout(Stdio::piped());
        if input.is_some() {
            cmd.stdin(Stdio::piped());
        }
        let mut child = cmd.spawn().context("Cannot start OpenSSH")?;
        let stdin = child.stdin.take();
        let write = async {
            if let (Some(mut pipe), Some(data)) = (stdin, input) {
                pipe.write_all(data).await?;
            }
            Ok::<_, std::io::Error>(())
        };
        let pid = child.id().context("Missing SSH process")?;
        let (written, output) = during_auth(auth, pid, async {
            let (written, output) = tokio::join!(write, child.wait_with_output());
            Ok((written, output?))
        })
        .await?;
        if output.status.code() == Some(255) {
            check_auth_error(auth, &String::from_utf8_lossy(&output.stderr))?;
        }
        ensure!(
            output.status.success(),
            "SSH failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        written?;
        Ok(String::from_utf8(output.stdout)?)
    }

    async fn prepare(&self, auth: Option<&Askpass<'_>>) -> Result<String> {
        self.validate()?;
        let probe = self
            .run(
                auth,
                r#"set -eu
printf '\nAIROOM\t%s\t%s\t%s\t' "$(uname -s)" "$(uname -m)" "$HOME"
if [ -x "$HOME/.airoom/ssh/airoom-server" ]; then
  sha256sum "$HOME/.airoom/ssh/airoom-server" | cut -d ' ' -f1
else
  echo missing
fi"#,
                None,
            )
            .await?;
        let fields: Vec<_> = probe
            .lines()
            .rev()
            .find(|s| s.starts_with("AIROOM\t"))
            .context("Invalid SSH probe response")?
            .split('\t')
            .collect();
        ensure!(
            fields.len() == 5 && fields[1] == "Linux",
            "A Linux SSH host is required"
        );
        let home = fields[3];
        ensure!(
            home.starts_with('/') && !home.contains([':', '%', '\r']),
            "Unsupported SSH home directory"
        );
        let socket = format!("{home}/.airoom/ssh/server.sock");
        ensure!(socket.len() < 108, "Remote Unix socket path is too long");
        let bytes = server_binary(fields[2]).await?;
        let digest = sha256_hex(&bytes);
        if digest != fields[4] {
            let install = format!(
                r#"set -eu
umask 077
dir="$HOME/.airoom/ssh"
mkdir -p "$dir"
test ! -L "$dir"
chmod 700 "$dir"
tmp=$(mktemp "$dir/upload.XXXXXXXX")
trap 'rm -f "$tmp"' EXIT
cat > "$tmp"
printf '%s  %s\n' '{digest}' "$tmp" | sha256sum -c - >/dev/null
chmod 700 "$tmp"
mv -f "$tmp" "$dir/airoom-server""#
            );
            self.run(auth, &install, Some(&bytes))
                .await
                .context("SSH server installation failed")?;
        }
        self.run(auth, r#"set -eu
umask 077
cd "$HOME/.airoom/ssh"
nohup "${SHELL:-sh}" -lc 'cd "$HOME" && exec "$HOME/.airoom/ssh/airoom-server" ssh-serve' </dev/null >>service.log 2>&1 &
pid=$!
i=0
while [ ! -S server.sock ]; do
  i=$((i+1))
  if [ "$i" -ge 100 ] || ! kill -0 "$pid" 2>/dev/null; then
    echo 'Cannot start airoom-server. Check ~/.airoom/ssh/service.log' >&2
    exit 1
  fi
  sleep 0.1
done"#, None).await?;
        Ok(socket)
    }
}

fn check_auth_error(auth: Option<&Askpass<'_>>, message: &str) -> Result<()> {
    if auth.is_some()
        && (message.contains("Permission denied (")
            || message.contains("Too many authentication failures")
            || message.contains("Authentication failed"))
    {
        bail!("SSH_PASSWORD_DENIED");
    }
    Ok(())
}

async fn server_binary(arch: &str) -> Result<Vec<u8>> {
    ensure!(
        matches!(arch, "x86_64" | "aarch64"),
        "Unsupported Linux architecture: {arch}"
    );
    #[cfg(airoom_ssh_bundle)]
    if arch == "x86_64" {
        return Ok(include_bytes!(env!("AIROOM_SSH_SERVER")).to_vec());
    }
    let exe = std::env::current_exe()?;
    let named = exe.with_file_name(format!("airoom-server-linux-{arch}"));
    if named.is_file() {
        return Ok(tokio::fs::read(named).await?);
    }
    #[cfg(target_os = "linux")]
    if arch == std::env::consts::ARCH {
        let sibling = exe.with_file_name("airoom-server");
        if sibling.is_file() {
            return Ok(tokio::fs::read(sibling).await?);
        }
    }
    bail!("Place a matching airoom-server-linux-{arch} next to the desktop executable")
}

pub struct Tunnel {
    child: Child,
    _dir: TempDir,
    pub client: Client,
    pub info: serde_json::Value,
}

impl Tunnel {
    pub async fn connect(target: &Target, password: Option<&str>) -> Result<Self> {
        timeout(Duration::from_secs(180), Self::open(target, password))
            .await
            .context("SSH connection timed out")?
    }

    async fn open(target: &Target, password: Option<&str>) -> Result<Self> {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let socket = dir.path().join("ssh.sock");
        ensure!(
            !socket.to_string_lossy().contains([':', '%']),
            "Unsupported temporary directory"
        );
        let askpass = password.map(|p| Askpass::bind(dir.path(), p)).transpose()?;
        let auth = askpass.as_ref();
        let remote = target.prepare(auth).await?;
        let errors = dir.path().join("forward.log");
        // Closing the desktop process also closes stdin, ending the tunnel.
        let child = target
            .command(auth)?
            .stdin(Stdio::piped())
            .stderr(std::fs::File::create(&errors)?)
            .arg("-L")
            .arg(format!("{}:{remote}", socket.display()))
            .arg("--")
            .arg(&target.host)
            .arg("exec cat >/dev/null")
            .spawn()?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .unix_socket(socket.clone())
            .read_timeout(Duration::from_secs(45))
            .build()?;
        let mut tunnel = Self {
            child,
            _dir: dir,
            client,
            info: serde_json::Value::Null,
        };
        let pid = tunnel.child.id().context("Missing SSH process")?;
        during_auth(auth, pid, tunnel.wait_ready(&socket, &errors, auth)).await?;
        Ok(tunnel)
    }

    async fn wait_ready(
        &mut self,
        socket: &std::path::Path,
        errors: &std::path::Path,
        auth: Option<&Askpass<'_>>,
    ) -> Result<()> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(18);
        let mut failures = 0;
        while tokio::time::Instant::now() < deadline {
            if let Some(status) = self.child.try_wait()? {
                let error = tokio::fs::read_to_string(errors).await.unwrap_or_default();
                if status.code() == Some(255) {
                    check_auth_error(auth, &error)?;
                }
                bail!("SSH forwarding failed: {}", error.trim());
            }
            if socket.exists() {
                if let Ok(response) = self
                    .client
                    .get("http://localhost/api/capabilities")
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                {
                    // Servers older than /api/capabilities answer 404.
                    let info: serde_json::Value = if response.status().is_success() {
                        response.json().await?
                    } else {
                        serde_json::Value::Null
                    };
                    ensure!(info["version"] == env!("CARGO_PKG_VERSION"),
                        "A different airoom-server version is running. Stop the remote SSH service after its tasks finish and reconnect");
                    self.info = info;
                    return Ok(());
                }
                failures += 1;
                if failures >= 6 {
                    break;
                }
            }
            sleep(Duration::from_millis(200)).await;
        }
        bail!("Cannot reach airoom-server. Check AllowStreamLocalForwarding and ~/.airoom/ssh/service.log")
    }

    pub async fn events(&self) -> Result<Response> {
        Ok(self
            .client
            .get("http://localhost/api/events")
            .send()
            .await?
            .error_for_status()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn password_is_separate_from_ssh_options_and_environment() -> Result<()> {
        let target = Target {
            host: "dev-team".into(),
            port: None,
        };
        let dir = tempfile::tempdir()?;
        let secret = format!("{:?}", std::time::Instant::now());
        let askpass = Askpass::bind(dir.path(), &secret)?;
        for auth in [None, Some(&askpass)] {
            let cmd = target.command(auth)?;
            let cmd = cmd.as_std();
            let has = |option: &str| cmd.get_args().any(|arg| arg == option);
            assert!(has("-oStrictHostKeyChecking=yes"));
            assert_eq!(has("-oBatchMode=yes"), auth.is_none());
            assert_eq!(has("-oPreferredAuthentications=password"), auth.is_some());
            assert_eq!(has("-oNumberOfPasswordPrompts=1"), auth.is_some());
            assert!(cmd
                .get_args()
                .all(|v| !v.to_string_lossy().contains(&secret)));
            assert!(cmd
                .get_envs()
                .filter_map(|(_, v)| v)
                .all(|v| !v.to_string_lossy().contains(&secret)));
            assert_eq!(
                check_auth_error(auth, "Permission denied (publickey,password).").is_err(),
                auth.is_some()
            );
            assert!(check_auth_error(auth, "Connection timed out").is_ok());
        }
        Ok(())
    }

    #[test]
    fn validates_destinations_and_separates_ports() {
        let mut target = Target {
            host: "dev-team".into(),
            port: None,
        };
        let label = target.label();
        target.port = Some(2222);
        assert_ne!(label, target.label());
        for host in ["dev-team", "dev@build.example", "::1"] {
            target.host = host.into();
            target.validate().unwrap();
        }
        for host in [
            "",
            "-V",
            "-oProxyCommand=x",
            "a@-b",
            "x y",
            "a;b",
            "a@b@c",
            "a\nb",
            "a$(b)",
        ] {
            target.host = host.into();
            assert!(target.validate().is_err());
        }
    }
}
