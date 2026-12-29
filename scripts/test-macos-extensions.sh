#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
host="$PWD"
plugins="$(cd "${1:-plugins}" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
umask 077
mkdir "$work/host" "$work/plugins" "$work/upgrade"
# Never replace trust settings in either checkout.
cp -R crates Cargo.toml Cargo.lock scripts src-tauri "$work/host/"
mkdir "$work/host/ui"
cp -R ui/src "$work/host/ui/"
cd "$plugins"
if [[ -f tooling/catalog.py ]]; then
    cp -R tooling Cargo.toml "$work/plugins/"
    packager=tooling/package-plugins.py
    serial=extensions/serial/backend/Cargo.toml
else
    cp -R scripts Cargo.toml catalog.json "$work/plugins/"
    packager=scripts/package-plugins.py
    serial=serial/Cargo.toml
fi
python3 - "$work/plugins" <<'PYTHON'
import json, pathlib, re, shutil, sys
root = pathlib.Path(sys.argv[1])
if pathlib.Path("tooling/catalog.py").is_file():
    names = [p.parent for p in pathlib.Path("extensions").glob("*/plugin.toml")]
    files = ("plugin.toml", "backend/Cargo.toml", "bmad.json", "skills")
else:
    names = []
    for item in json.loads(pathlib.Path("catalog.json").read_text()):
        if not re.fullmatch(r"[a-z][a-z0-9-]{0,47}", item["id"]):
            raise ValueError("Invalid extension id")
        names.append(pathlib.Path(item["id"]))
    files = ("Cargo.toml", "bmad.json", "skills")
for name in names:
    for file in files:
        source = name / file
        dst = root / source
        dst.parent.mkdir(parents=True, exist_ok=True)
        if source.is_dir():
            shutil.copytree(source, dst)
        elif source.is_file():
            shutil.copyfile(source, dst)
PYTHON
mkdir -p "$work/plugins/target"
cp -R "${CARGO_TARGET_DIR:-target}/plugin-catalog" "$work/plugins/target/"
cd "$work/plugins"
export PLUGIN_SIGNING_KEY="$work/dev.pem"
openssl genpkey -algorithm Ed25519 -out "$PLUGIN_SIGNING_KEY"
openssl pkey -in "$PLUGIN_SIGNING_KEY" -pubout -out release.pub
python3 - "$work/host/ui/src/pluginTrust.json" <<'PY'
import json, pathlib, subprocess, sys
trust = pathlib.Path(sys.argv[1])
data = json.loads(trust.read_text())
der = subprocess.check_output(["openssl","pkey","-pubin","-in","release.pub","-outform","DER"])
data["publicKey"] = der[-32:].hex()
trust.write_text(json.dumps(data))
PY
(
    unset CARGO_TARGET_DIR
    python3 "$packager" --from-catalog
    cp target/dist/airoom-serial-*.tar.gz "$work/upgrade/new.tar.gz"
    cp -R target/plugin-catalog "$work/signed"
    python3 - "$serial" <<'PY'
import json, pathlib, sys
path = pathlib.Path("target/plugin-catalog/serial/plugin.json")
manifest = json.loads(json.loads(path.read_text())["payload"])
crate = pathlib.Path(sys.argv[1])
crate.write_text(crate.read_text().replace('version = "'+manifest["version"]+'"', 'version = "0.0.1"', 1))
manifest["version"] = "0.0.1"
path.write_text(json.dumps(manifest))
PY
    python3 "$packager" --from-catalog
    cp target/dist/airoom-serial-*.tar.gz "$work/upgrade/old.tar.gz"
)
rm "$PLUGIN_SIGNING_KEY"
unset PLUGIN_SIGNING_KEY
export AIROOM_TEST_PLUGIN_DIR="$work/signed" AIROOM_TEST_UPGRADE_DIR="$work/upgrade"
cd "$work/host"
export CARGO_TARGET_DIR="${AIROOM_HOST_TARGET_DIR:-$host/target/extension-tests}"
skip=()
if [[ -z "${AIROOM_BMAD_FIXTURE:-}" ]]; then skip+=(--skip signed_review_is_version_bound); fi
if [[ -z "${AIROOM_BMAD_RAIL_FIXTURES:-}" ]]; then skip+=(--skip shared_voltage_is_checked); fi
cargo test --locked -p airoom-core --test plugins --test bmad --test bmad_extensions --test core_tests \
    -- --ignored --test-threads=1 ${skip[@]+"${skip[@]}"}
