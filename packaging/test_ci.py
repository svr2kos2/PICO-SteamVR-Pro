"""Exercise the packaging gates against the real Android builds, without release credentials."""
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
