use super::*;
use ring::signature::{UnparsedPublicKey, ED25519};
use std::{collections::BTreeMap, io::Write, sync::LazyLock, time::Duration};

pub(super) const MAX_PACKAGE: usize = 24 * 1024 * 1024;
pub(super) const MAX_INDEX: usize = 512 * 1024;
pub(super) static TRUST: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../ui/src/pluginTrust.json")).unwrap()
});

fn hex<const N: usize>(s: &str) -> Result<[u8; N]> {
    if s.len() != N * 2 || !s.is_ascii() {
        return Err(invalid("Invalid signature encoding"));
    }
    let mut bytes = [0; N];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| invalid("Invalid hex"))?;
    }
    Ok(bytes)
}

pub(super) fn signed(raw: &[u8]) -> Result<Value> {
    signed_by(raw, TRUST["publicKey"].as_str().unwrap())
}

pub(super) fn signed_by(raw: &[u8], public_key: &str) -> Result<Value> {
    let doc: Value = serde_json::from_slice(raw)?;
    let text = doc["payload"]
        .as_str()
        .ok_or_else(|| invalid("Unsigned plugin metadata"))?;
    let signature = hex::<64>(doc["signature"].as_str().unwrap_or(""))?;
    let key = hex::<32>(public_key)?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(text.as_bytes(), &signature)
        .map_err(|_| invalid("Plugin signature verification failed"))?;
    Ok(serde_json::from_str(text)?)
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() <= 48
        && id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && !matches!(
            id,
            "project" | "changes" | "extensions" | "constructor" | "prototype"
        )
}

pub(super) fn version(item: &Value) -> Result<semver::Version> {
    semver::Version::parse(item["version"].as_str().unwrap_or(""))
        .ok()
        .filter(|v| v.pre.is_empty() && v.build.is_empty())
        .ok_or_else(|| invalid("Invalid extension version"))
}

pub(super) fn compatible(item: &Value) -> bool {
    item["api"] == 1
        && item["platform"] == format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

#[derive(Default)]
pub(super) struct Catalog {
    pub tag: String,
    pub items: BTreeMap<String, Value>,
}
impl Catalog {
    fn parse(raw: &[u8]) -> Result<Self> {
        let data = signed(raw)?;
        Self::validate(&data)
    }

    pub(super) fn validate(data: &Value) -> Result<Self> {
        let tag = data["tag"].as_str().unwrap_or("");
        let tag_version = tag
            .strip_prefix('v')
            .ok_or_else(|| invalid("Invalid release tag"))?;
        version(&json!({"version":tag_version}))?;
        let rows = data["plugins"]
            .as_array()
            .ok_or_else(|| invalid("Missing plugins"))?;
        if data["schema"] != 1 || rows.len() > 256 {
            return Err(invalid("Unsupported catalog"));
        }
        let mut items = BTreeMap::new();
        // Catalogs can omit panelApi. The package manifest must always declare it.
        for item in rows
            .iter()
            .filter(|item| compatible(item) && item.get("panelApi").is_none_or(|api| api == 2))
        {
            let id = item["id"].as_str().unwrap_or("");
            let v = version(item)?;
            let size = item["size"].as_u64().unwrap_or(0);
            if !valid_id(id)
                || size == 0
                || size > MAX_PACKAGE as u64
                || item["asset"]
                    != format!(
                        "airoom-{id}-{v}-{}.tar.gz",
                        item["platform"].as_str().unwrap()
                    )
                || hex::<32>(item["sha256"].as_str().unwrap_or("")).is_err()
                || items.insert(id.to_owned(), item.clone()).is_some()
            {
                return Err(invalid("Invalid release entry"));
            }
        }
        Ok(Self {
            tag: tag.to_string(),
            items,
        })
    }

    pub fn cached(root: &Path) -> Self {
        let file = root.join("plugin-releases.json");
        if !file.metadata().is_ok_and(|s| s.len() <= MAX_INDEX as u64) {
            return Self::default();
        }
        fs::read(file)
            .ok()
            .and_then(|bytes| Self::parse(&bytes).ok())
            .unwrap_or_default()
    }
}

async fn download(path: &str, limit: usize) -> Result<Vec<u8>> {
    let repo = crate::models::UpdateConfig::default().repository;
    let base = std::env::var("AIROOM_PLUGIN_RELEASES")
        .unwrap_or_else(|_| format!("https://github.com/{repo}-plugins/releases"));
    download_from(&base, path, limit).await
}

pub(super) async fn download_from(base: &str, path: &str, limit: usize) -> Result<Vec<u8>> {
    let url = format!("{}/{path}", base.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .https_only(!cfg!(debug_assertions) || !base.starts_with("http://localhost:"))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(if limit == MAX_INDEX {
            15
        } else {
            120
        }))
        .user_agent("airoom-extensions/1")
        .build()?;
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|_| invalid("Cannot reach extension releases"))?;
    if !response.status().is_success() {
        return Err(invalid(&format!(
            "Extension release HTTP {}",
            response.status()
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| invalid("Interrupted extension download"))?
    {
        if bytes.len() + chunk.len() > limit {
            return Err(invalid("Extension download exceeds limit"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

impl PluginHost {
    pub async fn dispatch(
        &self,
        id: String,
        action: String,
        package: Option<String>,
    ) -> Result<Value> {
        self.dispatch_from(id, action, package, false).await
    }

    pub async fn dispatch_from(
        &self,
        id: String,
        action: String,
        package: Option<String>,
        local: bool,
    ) -> Result<Value> {
        if action == "refresh" && id == "catalog" {
            let bytes = download("latest/download/catalog.json", MAX_INDEX).await?;
            Catalog::parse(&bytes)?;
            let mut temp = tempfile::NamedTempFile::new_in(&self.0.root)?;
            temp.write_all(&bytes)?;
            temp.persist(self.0.root.join("plugin-releases.json"))
                .map_err(|e| e.error)?;
            return Ok(self.list());
        }
        if matches!(
            action.as_str(),
            "github" | "inspect" | "confirm-install" | "confirm-upgrade"
        ) {
            return self
                .source_request(id, action, package.unwrap_or_default())
                .await;
        }
        let host = self.clone();
        let mut expected = None;
        let mut archive = None;
        if matches!(action.as_str(), "install" | "upgrade") {
            if let Some(data) = package {
                if data.len() > MAX_PACKAGE * 4 / 3 {
                    return Err(invalid("Package exceeds 24 MiB"));
                }
                archive = Some(crate::media::decode_base64(&data)?);
            } else if let Some((tag, meta)) = self.remote_candidate(&id) {
                let path = format!("download/{}/{}", tag, meta["asset"].as_str().unwrap());
                let bytes = download(&path, meta["size"].as_u64().unwrap() as usize).await?;
                if meta["size"] != bytes.len()
                    || meta["sha256"] != format!("{:x}", Sha256::digest(&bytes))
                {
                    return Err(invalid("Package does not match the release catalog"));
                }
                archive = Some(bytes);
                expected = Some(meta);
            }
        } else if action == "query" {
            let raw = package.unwrap_or_default();
            let (caps, generation) = self.capabilities(&id)?;
            caps.authorize(local)?;
            if raw.len() > 65536 || !caps.query {
                return Err(invalid("Invalid panel request"));
            }
            let params: Value = serde_json::from_str(&raw)?;
            return tokio::task::spawn_blocking(move || {
                host.call_generation(&id, Some(&generation), "query", params)
            })
            .await
            .map_err(|_| invalid("Extension request failed"))?;
        }
        tokio::task::spawn_blocking(move || host.apply(&id, &action, archive, expected, None))
            .await
            .map_err(|_| invalid("Extension task failed"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_catalog_keeps_only_the_workspace_host_package() {
        let packages = ["linux-x86_64", "macos-aarch64"].map(|platform| {
            json!({"id":"serial", "api":1, "version":"1.1.1", "platform":platform,
                "asset":format!("airoom-serial-1.1.1-{platform}.tar.gz"),
                "size":200, "sha256":"00".repeat(32)})
        });
        let data = json!({"schema":1, "tag":"v1.2.3", "plugins":packages});
        let catalog = Catalog::validate(&data).unwrap();
        let native = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        if packages.iter().any(|p| p["platform"] == native) {
            assert_eq!(catalog.items.len(), 1);
            assert_eq!(catalog.items["serial"]["platform"], native);
        } else {
            assert!(catalog.items.is_empty());
        }
    }

    #[test]
    fn catalog_filters_and_rejects_unsafe_assets() {
        let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let item = json!({"id":"hello","api":1,"platform":platform,"asset":format!("airoom-hello-2.0.0-{platform}.tar.gz"),"size":1,"sha256":"ab".repeat(32),"version":"2.0.0"});
        let mut old = item.clone();
        old["panelApi"] = json!(1);
        let mut index = json!({"schema":1,"tag":"v1.2.3","plugins":[item,old,{"api":2}]});
        assert_eq!(Catalog::validate(&index).unwrap().items.len(), 1);
        assert!(Catalog::parse(&serde_json::to_vec(&index).unwrap()).is_err());
        index["plugins"][1] = item.clone();
        assert!(Catalog::validate(&index).is_err());
        index["plugins"][1]["asset"] = json!("../evil");
        index["plugins"][1]["id"] = json!("x");
        assert!(Catalog::validate(&index).is_err());
        for id in ["../foo", "", "A", "project", "constructor", "abc/def"] {
            assert!(!valid_id(id))
        }
    }
}
