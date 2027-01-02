"""Exercise the packaging gates against the real Android builds, without release credentials."""
import base64
import hashlib
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import ci


def pair(variant):
    def apk(folder):
        path, = (ci.ROOT / "android" / folder / "build/outputs/apk" / variant).glob("*.apk")
        return path
    return {"headset": apk("."), "input": apk("input")}


class DistributionTests(unittest.TestCase):
    def test_release_increment(self):
        ci.check_increment("12", "0.10.0", "11", "0.9.0")
        for code, version in [("11", "0.10.0"), ("10", "1.0.0"), ("12", "0.8.9"), ("12", "0.9.0")]:
            with self.assertRaisesRegex(ValueError, "must both increase"):
                ci.check_increment(code, version, "11", "0.9.0")

    def test_signing_rehearsal(self):
        # Exercise the real JDK and Android tools on branches without using release secrets.
        with tempfile.TemporaryDirectory() as temp, patch.object(ci, "OUT", Path(temp)):
            src = ci.stage_apks(pair("release"))
            key = Path(temp) / "test.p12"
            keytool = Path(os.environ["JAVA_HOME"]) / "bin/keytool.exe"
            password = secrets.token_hex(24)
            args = ["-keystore", key, "-alias", "test", "-storepass:env", "APK_STORE_PASSWORD"]
            with patch.dict(os.environ, APK_STORE_PASSWORD=password, APK_KEY_PASSWORD=password,
                            APK_KEY_ALIAS="test"):
                subprocess.run([keytool, "-genkeypair", *args, "-storetype", "PKCS12", "-keyalg", "RSA",
                                "-dname", "CN=Disposable packaging test", "-validity", "2"], check=True)
                cert = subprocess.check_output([keytool, "-exportcert", *args])
                data = base64.b64encode(key.read_bytes()).decode("ascii")
                os.environ["APK_KEYSTORE_BASE64"] = data
                os.environ["APK_CERT_SHA256"] = hashlib.sha256(cert).hexdigest()
                ci.verify_signing(src)
                self.assertFalse(list(Path(temp).rglob("headset.apk")))
                self.assertFalse((ci.OUT / "release").exists())
                os.environ["APK_KEYSTORE_BASE64"] = data
                os.environ["APK_CERT_SHA256"] = "0" * 64
                output = Path(temp) / "wrong.apk"
                with self.assertRaisesRegex(ValueError, "Wrong signing certificate"):
                    ci.sign_apks(src, output)
                self.assertFalse(output.exists())

    def test_release_rejects_debug(self):
        debug = pair("debug")
        with self.assertRaisesRegex(ValueError, "debuggable"):
            ci.check_pair(debug, debug=False)
        with self.assertRaisesRegex(ValueError, "debug key"):
            ci.certificate(debug["input"], debug=False)

    def test_versions_and_signers(self):
        with self.assertRaisesRegex(ValueError, "Unexpected version"):
            ci.check_pair(pair("release"), debug=False, version="invalid")
        with self.assertRaisesRegex(ValueError, "Wrong signing certificate"):
            ci.check_pair(pair("debug"), debug=True, fingerprint="0" * 64)
        with self.assertRaisesRegex(ValueError, "Expected a vX.Y.Z"):
            ci.check_tag("v1.0.0-dev")

    def test_release_embedding(self):
        release = pair("release")
        signed_input = pair("debug")["input"]
        with tempfile.TemporaryDirectory() as temp:
            aligned = ci.embed(release["headset"], signed_input, temp)
            subprocess.run([ci.android_tool("zipalign.exe"), "-c", "-P", "16", "4", aligned], check=True)
            with zipfile.ZipFile(aligned) as archive:
                self.assertIsNone(archive.testzip())
                self.assertEqual(archive.read("assets/input.apk"), signed_input.read_bytes())

            # Isolate the embedded-byte checks from signature verification.
            with patch.object(ci, "certificate", return_value="1" * 64):
                for outer in (release["headset"], aligned):
                    with self.assertRaisesRegex(ValueError, "byte-identical"):
                        ci.check_pair(dict(release, headset=outer), debug=False, fingerprint="1" * 64)


if __name__ == "__main__":
    unittest.main()
