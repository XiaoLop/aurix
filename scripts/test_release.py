import base64
import hashlib
import json
import tempfile
import unittest
from pathlib import Path

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

from release import prepare, validate


class ReleaseTests(unittest.TestCase):
    def test_tag(self):
        self.assertFalse(validate("1.2.3", "v1.2.3"))
        self.assertTrue(validate("1.2.3-rc.1", "v1.2.3-rc.1"))
        for tag in ("1.2.3", "v1.2.4", "v1.2.3-beta"):
            with self.assertRaises(ValueError):
                validate("1.2.3", tag)

    def test_assets(self):
        key = Ed25519PrivateKey.generate()
        public = key.public_key()
        with tempfile.TemporaryDirectory() as root:
            folder = Path(root)
            exe = folder / "AURIX-1.2.3-x64-Setup.exe"
            exe.write_bytes(b"MZtest")
            with self.assertRaises(InvalidSignature):
                prepare(folder, "1.2.3", "example/aurix", key, Ed25519PrivateKey.generate().public_key())
            prepare(folder, "1.2.3", "example/aurix", key, public)
            manifest = folder / "latest.json"
            for path in (exe, manifest):
                signature = base64.b64decode(Path(str(path) + ".sig").read_bytes(), validate=True)
                public.verify(signature, path.read_bytes())
                with self.assertRaises(InvalidSignature):
                    public.verify(signature, path.read_bytes() + b"!")
            asset = json.loads(manifest.read_bytes())["platforms"]["windows-x86_64"]
            self.assertEqual(asset["sha256"], hashlib.sha256(exe.read_bytes()).hexdigest())
            self.assertEqual(asset["signature"], exe.with_suffix(".exe.sig").read_text())
            self.assertEqual(asset["url"], f"https://github.com/example/aurix/releases/download/v1.2.3/{exe.name}")


if __name__ == "__main__":
    unittest.main()
