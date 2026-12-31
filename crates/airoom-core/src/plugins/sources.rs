use super::*;

use catalog::{download_from, MAX_INDEX, MAX_PACKAGE, TRUST};
use serde::{Deserialize, Serialize};

const OFFICIAL_IDS: [&str; 3] = ["serial", "terminal", "hardware"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Source {
    repository: Option<String>,
    public_key: Option<String>,
    manifest_hash: Option<String>,
}

impl Source {
    pub fn read(dir: &Path) -> Result<Option<Self>> {
        let file = dir.join("source.json");
        if !file.try_exists()? {
            return Ok(None);
        }
        let meta = file.symlink_metadata()?;
        if !meta.is_file() || meta.len() > 1024 {
            return Err(invalid("Invalid extension source"));
        }
        Ok(Some(serde_json::from_slice(&fs::read(file)?)?))
    }

    pub fn official(&self) -> bool {
        self.public_key
            .as_deref()
            .is_some_and(|k| TRUST["publicKey"] == k)
    }

    pub(super) fn allows_workspace_records(&self) -> bool {
        // Local development packages are confirmed against the exact manifest at install.
        self.official() || (self.repository.is_none() && self.manifest_hash.is_some())
    }

    pub fn same_publisher(old: Option<&Self>, new: Option<&Self>) -> bool {
        match (old, new) {
            (Some(a), Some(b)) => a.public_key == b.public_key && a.repository == b.repository,
            (None, None) => true,
            _ => false,
        }
    }

    pub fn verify(&self, id: &str, raw: &[u8]) -> Result<Value> {
        if !self.official() && OFFICIAL_IDS.contains(&id) {
            return Err(invalid("This extension requires an official signature"));
        }
        match (&self.public_key, &self.manifest_hash) {
            (Some(key), None) => catalog::signed_by(raw, key),
            (None, Some(hash)) if self.repository.is_none() && *hash == digest(raw) => {
                let doc: Value = serde_json::from_slice(raw)?;
                if ["signature", "payload", "publicKey"]
                    .iter()
                    .any(|k| doc.get(k).is_some())
                {
                    return Err(invalid("Expected a local development manifest"));
                }
                Ok(doc)
            }
            _ => Err(invalid(
                "Unrecognized extension source or changed local manifest",
            )),
        }
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn github_repo(input: &str) -> Result<String> {
    let input = input.trim();
    let path = input
        .strip_prefix("https://github.com/")
        .unwrap_or(input)
        .trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/').unwrap_or_default();
    if owner.is_empty()
        || owner.len() > 39
        || name.is_empty()
        || name.len() > 100
        || matches!(name, "." | "..")
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err(invalid("Expected https://github.com/owner/repository"));
    }
    Ok(path.to_ascii_lowercase())
}

fn publisher(doc: &Value) -> Result<String> {
    let key = doc
        .get("publicKey")
        .unwrap_or(&TRUST["publicKey"])
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| invalid("Invalid publisher public key"))?;
    Ok(key.to_ascii_lowercase())
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    id: String,
    title: String,
    version: String,
    sha256: String,
    source: Option<Source>,
}

impl Offer {
    fn new(id: &str, meta: &Value, sha256: String, source: Option<Source>) -> Self {
        Self {
            id: id.into(),
            title: meta["title"].as_str().unwrap_or(id).into(),
            version: meta["version"].as_str().unwrap().into(),
            sha256,
            source,
        }
    }
}

fn inspect_archive(id: &str, bytes: &[u8]) -> Result<Offer> {
    let stage = tempfile::tempdir()?;
    let dir = stage.path();
    package::extract(id, bytes, dir)?;
    let path = dir.join("plugin.json");
    if path.metadata()?.len() > 65536 {
        return Err(invalid("Invalid plugin metadata"));
    }
    let raw = fs::read(path)?;
    let doc: Value = serde_json::from_slice(&raw)?;
    let source = if OFFICIAL_IDS.contains(&id) {
        None
    } else if ["payload", "signature", "publicKey"]
        .iter()
        .any(|k| doc.get(k).is_some())
    {
        let key = publisher(&doc)?;
        (TRUST["publicKey"] != key).then_some(Source {
            repository: None,
            public_key: Some(key),
            manifest_hash: None,
        })
    } else {
        Some(Source {
            repository: None,
            public_key: None,
            manifest_hash: Some(digest(&raw)),
        })
    };
    if let Some(source) = &source {
        fs::write(dir.join("source.json"), serde_json::to_vec(source)?)?;
    }
    let meta = manifest(dir, id)?;
    verify(dir, id)?;
    Ok(Offer::new(id, &meta, digest(bytes), source))
}

struct Repository {
    base: String,
    catalog: Catalog,
    source: Source,
}

impl Repository {
    async fn fetch(input: &str) -> Result<Self> {
        let repo = github_repo(input)?;
        let base = format!("https://github.com/{repo}/releases");
        Self::load(repo, base).await
    }

    async fn load(repo: String, base: String) -> Result<Self> {
        let bytes = download_from(&base, "latest/download/catalog.json", MAX_INDEX).await?;
        let key = publisher(&serde_json::from_slice(&bytes)?)?;
        let data = catalog::signed_by(&bytes, &key)?;
        let mut catalog = Catalog::validate(&data)?;
        let source = Source {
            repository: Some(repo),
            public_key: Some(key),
            manifest_hash: None,
        };
        catalog
            .items
            .retain(|id, _| source.official() || !OFFICIAL_IDS.contains(&id.as_str()));
        if catalog.items.is_empty() {
            return Err(invalid("No compatible extensions in this GitHub release"));
        }
        Ok(Self {
            base,
            catalog,
            source,
        })
    }

    fn offers(&self) -> Vec<Offer> {
        self.catalog
            .items
            .iter()
            .map(|(id, meta)| {
                Offer::new(
                    id,
                    meta,
                    meta["sha256"].as_str().unwrap().into(),
                    Some(self.source.clone()),
                )
            })
            .collect()
    }

    async fn download(&self, offer: &Offer) -> Result<Vec<u8>> {
        if !self.offers().contains(offer) {
            return Err(invalid(
                "Release or publisher changed. Check the repository again",
            ));
        }
        let meta = &self.catalog.items[&offer.id];
        let size = meta["size"].as_u64().unwrap() as usize;
        let path = format!(
            "download/{}/{}",
            self.catalog.tag,
            meta["asset"].as_str().unwrap()
        );
        let bytes = download_from(&self.base, &path, size).await?;
        if bytes.len() != size || digest(&bytes) != offer.sha256 {
            return Err(invalid("Package does not match the GitHub release"));
        }
        Ok(bytes)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    offer: Offer,
    archive: Option<String>,
}

fn decode(data: &str) -> Result<Vec<u8>> {
    if data.len() > MAX_PACKAGE * 4 / 3 {
        return Err(invalid("Package exceeds 24 MiB"));
    }
    crate::media::decode_base64(data)
}

impl PluginHost {
    pub(super) async fn source_request(
        &self,
        id: String,
        action: String,
        data: String,
    ) -> Result<Value> {
        if !valid_id(&id) {
            return Err(invalid("Invalid extension id"));
        }
        if action == "github" {
            return Ok(serde_json::to_value(
                Repository::fetch(&data).await?.offers(),
            )?);
        }
        let host = self.clone();
        if action == "inspect" {
            return tokio::task::spawn_blocking(move || {
                Ok(serde_json::to_value(inspect_archive(
                    &id,
                    &decode(&data)?,
                )?)?)
            })
            .await
            .map_err(|_| invalid("Package inspection failed"))?;
        }
        let Confirmation { offer, archive } = serde_json::from_str(&data)?;
        if offer.id != id {
            return Err(invalid("Unexpected extension ID"));
        }
        let remote = match (
            offer.source.as_ref().and_then(|s| s.repository.as_ref()),
            &archive,
        ) {
            (Some(repo), None) => Some(Repository::fetch(repo).await?.download(&offer).await?),
            (None, Some(_)) => None,
            _ => return Err(invalid("Unexpected extension source")),
        };
        tokio::task::spawn_blocking(move || {
            let bytes = if let Some(bytes) = remote {
                bytes
            } else {
                let bytes = decode(archive.as_deref().unwrap())?;
                if inspect_archive(&id, &bytes)? != offer {
                    return Err(invalid("Local package changed. Select it again"));
                }
                bytes
            };
            let action = match action.as_str() {
                "confirm-install" => "install",
                "confirm-upgrade" => "upgrade",
                _ => return Err(invalid("Missing installation confirmation")),
            };
            host.apply(
                &id,
                action,
                Some(bytes),
                Some(json!({"version":offer.version})),
                offer.source,
            )
        })
        .await
        .map_err(|_| invalid("Extension installation failed"))?
    }
}

#[cfg(test)]
mod tests;
