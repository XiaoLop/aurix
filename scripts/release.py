# /// script
# requires-python = ">=3.12"
# dependencies = ["cryptography==46.0.5", "semver==3.0.4"]
# ///
"""Validate release tags and sign Windows update files without executing the installer."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import tomllib

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from semver import Version


def validate(version, tag):
    parsed = Version.parse(version)
    if parsed.build or tag != f"v{version}":
        raise ValueError("Expected v<Cargo.toml version> without build metadata")
    return bool(parsed.prerelease)


def encode(data):
    return base64.b64encode(data).decode("ascii")


def prepare(folder, version, repo, key, public):
    name = f"AURIX-{version}-x64-Setup.exe"
    installer = folder / name
    data = installer.read_bytes()
    if not data.startswith(b"MZ"):
        raise ValueError("Invalid Windows installer")

    def sign(path, content):
        signature = key.sign(content)
        public.verify(signature, content)
        encoded = encode(signature)
        path.with_name(path.name + ".sig").write_bytes(encoded.encode("ascii"))
        return encoded

    digest = hashlib.sha256(data).hexdigest()
    manifest = {
        "version": version,
        "notes_url": f"https://github.com/{repo}/releases/tag/v{version}",
        "platforms": {"windows-x86_64": {
            "url": f"https://github.com/{repo}/releases/download/v{version}/{name}",
            "sha256": digest,
            "size": len(data),
            "signature": sign(installer, data),
        }},
    }
    path = folder / "latest.json"
    content = (json.dumps(manifest, indent=2) + "\n").encode()
    path.write_bytes(content)
    sign(path, content)
    (folder / "SHA256SUMS.txt").write_bytes(f"{digest}  {name}\n".encode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["check", "preview", "sign", "keygen"])
    parser.add_argument("--key-file", type=Path)
    parser.add_argument("--tag")
    parser.add_argument("--dir", type=Path, default=Path("dist"))
    args = parser.parse_args()
    if args.action == "keygen":
        if not args.key_file or args.key_file.resolve().is_relative_to(Path(__file__).resolve().parents[1]):
            parser.error("Specify --key-file outside the repository")
        key = Ed25519PrivateKey.generate()
        with os.fdopen(os.open(args.key_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as out:
            out.write(encode(key.private_bytes_raw()))
        print("AURIX_PUBLIC_KEY=" + encode(key.public_key().public_bytes_raw()))
        return
    version = tomllib.loads(Path("Cargo.toml").read_text("utf-8"))["package"]["version"]
    preview = args.action == "preview"
    prerelease = validate(version, f"v{version}" if preview else args.tag)
    if args.action == "check":
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
            print(f"prerelease={str(prerelease).lower()}", file=output)
        return
    if preview:
        key = Ed25519PrivateKey.generate()
        public = key.public_key()
        print("Temporary preview public key:", encode(public.public_bytes_raw()))
    else:
        key = Ed25519PrivateKey.from_private_bytes(
            base64.b64decode(os.environ["AURIX_SIGNING_KEY"], validate=True))
        public = Ed25519PublicKey.from_public_bytes(
            base64.b64decode(os.environ["AURIX_PUBLIC_KEY"], validate=True))
    prepare(args.dir, version, os.environ["GITHUB_REPOSITORY"], key, public)


if __name__ == "__main__":
    main()
