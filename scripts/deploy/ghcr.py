"""Derive the two native Bake plans and direct Compose overlay from the same services."""
import argparse
import json
from pathlib import Path
import re
import subprocess
from tempfile import NamedTemporaryFile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--resolve", action="store_true", help="pin all service images for this checkout")
parser.add_argument("--arch", choices=["amd64", "arm64"], default="amd64")
parser.add_argument("--revision")
parser.add_argument("--repository", default="supermarsx/universus")
args = parser.parse_args()
root = Path(__file__).resolve().parents[2]
if not args.revision:
    args.revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
if not re.fullmatch("[a-f0-9]{40}", args.revision):
    parser.error("expected a full SHA-1 Git commit")
repo = args.repository.lower()
if not re.fullmatch("[a-z0-9][a-z0-9-]*/[a-z0-9][a-z0-9._-]*", repo):
    parser.error("expected owner/repository")
config = subprocess.check_output([
    "docker", "compose", "--profile", "*", "-f", "docker-compose.yml",
    "config", "--no-interpolate", "--no-env-resolution", "--no-path-resolution",
    "--format", "json",
], cwd=root)
targets = {"local-env": {
    "context": ".", "dockerfile": "crates/Dockerfile.service", "target": "local-env"
}}
services = {}
for service, spec in sorted(json.loads(config)["services"].items()):
    if "build" not in spec:
        continue
    build = spec["build"]
    name = build.get("args", {}).get("BIN_NAME") or Path(build["context"]).name
    if not re.fullmatch("[a-z0-9-]+", name) or targets.setdefault(name, build) != build:
        raise SystemExit(f"ambiguous package for {service}")
    services[service] = name

if args.resolve:
    # Resolve each package once, including the shared migration image. Replace
    # the previous overlay only after every manifest was found and validated.
    refs = {}
    for name in sorted(set(services.values())):
        image = f"ghcr.io/{repo}/{name}"
        digest = subprocess.check_output([
            "docker", "buildx", "imagetools", "inspect", f"{image}:sha-{args.revision}",
            "--format", "{{.Manifest.Digest}}",
        ], text=True).strip()
        if not re.fullmatch("sha256:[a-f0-9]{64}", digest):
            raise SystemExit(f"missing content digest for {image}")
        refs[name] = f"{image}@{digest}"
    lines = [f"# Universus {args.revision}", "services:"]
    for service, name in services.items():
        lines.extend([f"  {service}:", "    build: !reset null", f"    image: {refs[name]}"])
    folder = root / ".deploy.local"
    if folder.is_symlink():
        raise SystemExit(".deploy.local must not be a symbolic link")
    folder.mkdir(mode=0o700, exist_ok=True)
    overlay = folder / "docker-compose.ghcr.yml"
    with NamedTemporaryFile(mode="w", dir=folder, delete=False, encoding="utf-8") as temp:
        temp.write("\n".join(lines) + "\n")
    Path(temp.name).replace(overlay)
    print(overlay)
    raise SystemExit(0)

for name, target in targets.items():
    target["platforms"] = [f"linux/{args.arch}"]
    target["tags"] = [f"ghcr.io/{repo}/{name}:sha-{args.revision}-{args.arch}"]
    target["labels"] = {
        "org.opencontainers.image.source": f"https://github.com/{args.repository}",
        "org.opencontainers.image.revision": args.revision,
    }

print(json.dumps({"group": {"default": {"targets": sorted(targets)}}, "target": targets}))
