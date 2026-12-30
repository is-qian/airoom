use super::*;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::io::{BufRead, BufReader, Write};

fn key() -> Ed25519KeyPair {
    let bytes = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap()
}

fn sign(data: &Value, author: &Ed25519KeyPair) -> Value {
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let payload = data.to_string();
    json!({"publicKey":hex(author.public_key().as_ref()),"payload":payload,
           "signature":hex(author.sign(payload.as_bytes()).as_ref())})
}

fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn archive(id: &str, edit: impl FnOnce(Value) -> Value) -> Vec<u8> {
    archive_with_files(id, &[], edit)
}

fn archive_with_files(id: &str, assets: &[&str], edit: impl FnOnce(Value) -> Value) -> Vec<u8> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    let mut add = |name: &str, bytes: &[u8]| {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, format!("{id}/{name}"), bytes)
            .unwrap();
    };
    let mut meta = json!({"id":id, "version":"1.0.0","api":1, "panelApi":2,
        "packageAssets":assets, "platform":platform(),"sha256":{}});
    let executable = format!("airoom-plugin-{id}{}", std::env::consts::EXE_SUFFIX);
    for file in ["panel.js", executable.as_str()]
        .into_iter()
        .chain(assets.iter().copied())
    {
        meta["sha256"][file] = json!(digest(file.as_bytes()));
        add(file, file.as_bytes());
    }
    add("plugin.json", edit(meta).to_string().as_bytes());
    tar.into_inner().unwrap().finish().unwrap()
}

#[test]
fn only_panel_api_two_packages_can_be_installed_or_loaded() {
    let author = key();
    let root = tempfile::tempdir().unwrap();
    let host = PluginHost::new(root.path(), broadcast::channel(1).0);
    let dir = root.path().join("plugins/demo");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("generation"), "test").unwrap();
    for api in [
        Some(json!(2)),
        None,
        Some(Value::Null),
        Some(json!(1)),
        Some(json!("2")),
        Some(json!(3)),
    ] {
        let supported = api == Some(json!(2));
        let bytes = archive("demo", |mut meta| {
            if let Some(api) = api {
                meta["panelApi"] = api;
            } else {
                meta.as_object_mut().unwrap().remove("panelApi");
            }
            let raw = meta.to_string();
            let source = json!({"manifestHash":digest(raw.as_bytes())});
            fs::write(dir.join("source.json"), source.to_string()).unwrap();
            fs::write(dir.join("plugin.json"), raw).unwrap();
            fs::write(dir.join("panel.js"), "panel.js").unwrap();
            sign(&meta, &author)
        });
        assert_eq!(inspect_archive("demo", &bytes).is_ok(), supported);
        assert_eq!(host.enabled("demo"), supported);
        assert_eq!(host.manage("demo", "panel").is_ok(), supported);
        assert_eq!(host.list()[0]["incompatible"], !supported);
    }
    host.manage("demo", "uninstall").unwrap();
    assert!(!dir.exists());
    let undeclared = archive("demo", |mut meta| {
        meta.as_object_mut().unwrap().remove("packageAssets");
        meta
    });
    assert!(inspect_archive("demo", &undeclared).is_err());
}

#[test]
fn declared_resources_are_checked_against_archive_and_manifest() {
    let declare = |mut meta: Value| {
        meta["packageAssets"] = json!(["terms.txt"]);
        meta
    };
    let good = archive_with_files("demo", &["terms.txt"], declare);
    assert!(inspect_archive("demo", &good).is_ok());
    let extra = archive_with_files("demo", &["terms.txt", "extra.txt"], declare);
    assert!(inspect_archive("demo", &extra).is_err());
    let missing = archive_with_files("demo", &[], declare);
    assert!(inspect_archive("demo", &missing).is_err());
    let bad = archive_with_files("demo", &["terms.txt"], |m| {
        let mut m = declare(m);
        m["sha256"]["terms.txt"] = json!("changed");
        m
    });
    assert!(inspect_archive("demo", &bad).is_err());
}

#[test]
fn normalize_public_github_repository_paths() {
    for input in [
        "https://github.com/Team/Sample.git/",
        "team/sample",
        " Team/Sample ",
    ] {
        assert_eq!(github_repo(input).unwrap(), "team/sample");
    }
    for input in [
        "",
        "https://example.org/a/b",
        "https://github.com/a/b/releases",
        "a/..",
        "a/b?x=1",
        "a/b#x",
        "a/b%2fc",
        "user@host/repo",
        "https://github.com@other/a/b",
    ] {
        assert!(github_repo(input).is_err(), "{input}");
    }
}

#[test]
fn inspect_pins_local_content_and_never_relabels_bad_signatures() {
    let raw = archive("hello", |m| m);
    let offer = inspect_archive("hello", &raw).unwrap();
    let source = offer.source.unwrap();
    assert!(source.manifest_hash.is_some());
    assert!(source.verify("hello", b"{}").is_err());
    assert!(inspect_archive("terminal", &archive("terminal", |m| m)).is_err());
    let author = key();
    let signed = archive("hello", |m| sign(&m, &author));
    let other = inspect_archive("hello", &signed).unwrap().source.unwrap();
    assert!(other.public_key.is_some());
    assert!(!Source::same_publisher(Some(&source), Some(&other)));
    assert!(inspect_archive(
        "hello",
        &archive("hello", |mut m| {
            m["signature"] = json!("");
            m
        })
    )
    .is_err());
    assert!(inspect_archive(
        "hello",
        &archive("hello", |mut m| {
            m["sha256"]["panel.js"] = json!("");
            m
        })
    )
    .is_err());
    assert!(inspect_archive(
        "hello",
        &archive("hello", |mut m| {
            m["platform"] = json!("unsupported");
            m
        })
    )
    .is_err());
}

#[tokio::test]
async fn confirm_checks_the_reviewed_bytes_before_installing() {
    let dir = tempfile::tempdir().unwrap();
    let host = PluginHost::new(dir.path(), broadcast::channel(1).0);
    let data = crate::media::encode_base64(&archive("hello", |m| m));
    let mut offer = host
        .dispatch("hello".into(), "inspect".into(), Some(data.clone()))
        .await
        .unwrap();
    assert!(!dir.path().join("plugins").exists());
    assert!(host
        .dispatch("hello".into(), "install".into(), Some(data.clone()))
        .await
        .is_err());
    offer["sha256"] = json!("wrong");
    let body = json!({"offer":offer, "archive":data}).to_string();
    let error = host
        .dispatch("hello".into(), "confirm-install".into(), Some(body))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("package changed"));
    assert!(!dir.path().join("plugins/hello").exists());
}

#[cfg(debug_assertions)]
fn releases(data: Vec<(String, Vec<u8>)>) -> String {
    let listener = std::net::TcpListener::bind(("localhost", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for (path, bytes) in data {
            let (mut io, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&io).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET /releases/{path} HTTP/1.1")
            );
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            write!(
                io,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            io.write_all(&bytes).unwrap();
        }
    });
    format!("http://localhost:{port}/releases")
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn repository_pins_signed_releases_and_checks_assets() {
    let author = key();
    let bytes = archive("hello", |m| sign(&m, &author));
    let asset = format!("airoom-hello-1.0.0-{}.tar.gz", platform());
    let meta = json!({"api":1,"id":"hello","platform":platform(),"asset":asset,"version":"1.0.0",
        "size":bytes.len(),"sha256":digest(&bytes)});
    let catalog = json!({"schema":1,"tag":"v2.0.0","plugins":[meta]});
    let signed = sign(&catalog, &author);
    let path = "latest/download/catalog.json".to_string();
    let download = format!("download/v2.0.0/{asset}");
    let base = releases(vec![
        (path.clone(), signed.to_string().into_bytes()),
        (download.clone(), bytes.clone()),
        (download, vec![0; bytes.len()]),
    ]);
    let repo = Repository::load("team/sample".into(), base).await.unwrap();
    let mut offer = repo.offers().remove(0);
    let received = repo.download(&offer).await.unwrap();
    assert_eq!(received, bytes);
    assert!(repo.download(&offer).await.is_err());
    let dir = tempfile::tempdir().unwrap();
    package::extract("hello", &received, dir.path()).unwrap();
    assert!(read_manifest(dir.path(), "hello", offer.source.as_ref()).is_ok());
    let original = offer.source.clone();
    offer.source.as_mut().unwrap().public_key = Some("00".repeat(32));
    assert!(!Source::same_publisher(
        original.as_ref(),
        offer.source.as_ref()
    ));
    assert!(repo.download(&offer).await.is_err());
    assert!(read_manifest(dir.path(), "hello", offer.source.as_ref()).is_err());
    let mut changed = signed;
    changed["payload"] = json!("{}");
    for invalid in [changed, catalog] {
        let base = releases(vec![(path.clone(), invalid.to_string().into_bytes())]);
        assert!(Repository::load("team/sample".into(), base).await.is_err());
    }
}

#[cfg(debug_assertions)]
#[tokio::test]
#[ignore = "requires two signed single-plugin release directories under AIROOM_TEST_COMMUNITY_RELEASES"]
async fn community_install_and_upgrade_with_real_packages() {
    let releases_dir = PathBuf::from(std::env::var_os("AIROOM_TEST_COMMUNITY_RELEASES").unwrap());
    let root = tempfile::tempdir().unwrap();
    let host = PluginHost::new(root.path(), broadcast::channel(8).0);
    for (folder, action) in [("old", "install"), ("new", "upgrade")] {
        let dist = releases_dir.join(folder);
        let catalog = fs::read(dist.join("catalog.json")).unwrap();
        let doc: Value = serde_json::from_slice(&catalog).unwrap();
        let data = catalog::signed_by(&catalog, &publisher(&doc).unwrap()).unwrap();
        let index = Catalog::validate(&data).unwrap();
        let asset = index.items.values().next().unwrap()["asset"]
            .as_str()
            .unwrap();
        let base = releases(vec![
            ("latest/download/catalog.json".into(), catalog),
            (
                format!("download/{}/{asset}", index.tag),
                fs::read(dist.join(asset)).unwrap(),
            ),
        ]);
        let repository = Repository::load("example/roomies".into(), base)
            .await
            .unwrap();
        let offer = repository.offers().remove(0);
        let bytes = repository.download(&offer).await.unwrap();
        let id = offer.id.as_str();
        let inspected = inspect_archive(id, &bytes).unwrap();
        assert_eq!(
            inspected.source.unwrap().public_key,
            repository.source.public_key
        );
        let expected = json!({"version":offer.version});
        if action == "upgrade" {
            let mut changed = repository.source.clone();
            changed.repository = Some("example/different".into());
            assert!(host
                .apply(
                    id,
                    action,
                    Some(bytes.clone()),
                    Some(expected.clone()),
                    Some(changed)
                )
                .is_err());
        }
        host.apply(id, action, Some(bytes), Some(expected), offer.source)
            .unwrap();
        let list = host.list();
        let item = list
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap();
        assert_eq!(item["version"], offer.version);
        assert_eq!(item["source"]["repository"], "example/roomies");
        if action == "install" {
            assert!(host.enabled(id));
            host.manage(id, "disable").unwrap();
        } else {
            assert!(!host.enabled(id));
            host.manage(id, "enable").unwrap();
            assert!(host.manage(id, "panel").unwrap()["code"].is_string());
            host.manage(id, "uninstall").unwrap();
        }
    }
}
