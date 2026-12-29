#!/usr/bin/env python3
"""Scaffold and manifest checks. Native MakeAppx check is optional and uses a disposable tiny fixture executable."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile

import build_msix as msix
import build_store_candidate as reserved


class StorePackageTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        # Test identity is synthetic, not a reserved app ID or production publisher.
        self.args = argparse.Namespace(
            package_name="TestFixture.Leeway",
            publisher="CN=Disposable Test, O=Test & Check",
            publisher_display_name="Fixture & Test",
            display_name="Leeway & Test",
            app_version="0.1.234",
            package_version="1.1.234.0",
            output=self.root / "candidate",
            prepare_only=True,
        )

    def test_prepare_exact_identity_and_full_trust_manifest(self):
        payload, config = msix.prepare(self.args)
        root = ET.parse(payload / "AppxManifest.xml").getroot()
        f = lambda n: msix.tag(msix.F, n)
        identity = root.find(f("Identity"))
        self.assertEqual(identity.attrib, {
            "Name": self.args.package_name,
            "Publisher": self.args.publisher,
            "Version": self.args.package_version,
            "ProcessorArchitecture": "x64",
        })
        props = root.find(f("Properties"))
        self.assertEqual(props.findtext(f("DisplayName")), self.args.display_name)
        self.assertEqual(props.findtext(f("PublisherDisplayName")), self.args.publisher_display_name)
        apps = root.find(f("Applications"))
        self.assertEqual(len(apps), 1)
        self.assertEqual(apps[0].get("Executable"), msix.EXE)
        self.assertEqual(apps[0].get("EntryPoint"), "Windows.FullTrustApplication")
        caps = root.find(f("Capabilities"))
        self.assertEqual([(c.tag, c.get("Name")) for c in caps],
                         [(msix.tag(msix.RESCAP, "Capability"), "runFullTrust")])
        self.assertEqual(root.find(f("Dependencies"))[0].get("Name"), "Windows.Desktop")
        for name, size in msix.LOGOS.items():
            self.assertEqual(msix.png_size(payload / "Assets" / name), size)
        self.assertFalse((payload / msix.EXE).exists())
        self.assertFalse(list(self.args.output.glob("*.msix")))
        profile = json.loads(config.read_text(encoding="utf-8"))
        self.assertEqual(profile["version"], self.args.app_version)
        self.assertFalse(profile["bundle"]["active"])
        self.assertFalse(profile["bundle"]["createUpdaterArtifacts"])
        self.assertEqual(profile["plugins"]["updater"], {"pubkey": "", "endpoints": []})
        # The ordinary direct-download config is not replaced.
        standard = json.loads((msix.DESKTOP / "tauri.conf.json").read_text(encoding="utf-8"))
        self.assertTrue(standard["bundle"]["active"])
        self.assertTrue(standard["plugins"]["updater"]["endpoints"])
        with self.assertRaisesRegex(ValueError, "already exists"):
            msix.prepare(self.args)

    def test_invalid_identity_and_versions_fail_before_creating_output(self):
        for field, bad in [
            ("package_name", "<PACKAGE NAME>"), ("publisher", "<PUBLISHER>"), ("publisher", "No CN"),
            ("publisher_display_name", ""), ("display_name", " bad "),
            ("app_version", "0.1.65536"), ("app_version", "0.1.2-beta"),
            ("package_version", "0.1.2.0"), ("package_version", "1.1.2.1"),
            ("package_version", "1.1.65536.0"), ("package_version", "01.1.2.0"),
        ]:
            with self.subTest(field=field, bad=bad):
                old = getattr(self.args, field)
                setattr(self.args, field, bad)
                try:
                    with self.assertRaises(ValueError):
                        msix.prepare(self.args)
                    self.assertFalse(self.args.output.exists())
                finally:
                    setattr(self.args, field, old)

    def test_reserved_identity_and_candidate_version_track(self):
        data = reserved.identity()
        self.assertEqual(data["name"], "NidhaAI.TryLeeway")
        self.assertEqual(data["publisher"], "CN=9CCB7C07-3382-4B98-8D5C-3D754C50BD72")
        self.assertEqual(data["package_family_name"], "NidhaAI.TryLeeway_2w8mj2e8f783g")
        self.assertEqual(data["display_name"], "Leeway")
        self.assertEqual(data["publisher_display_name"], "NidhaAI")
        args = reserved.candidate_args(data, 3, 2, self.root / "reserved")
        self.assertEqual(args.package_version, "1.3.2.0")
        payload, _ = msix.prepare(args)
        manifest = ET.parse(payload / "AppxManifest.xml").getroot()
        identity = manifest.find(msix.tag(msix.F, "Identity"))
        self.assertEqual(identity.get("Name"), data["name"])
        self.assertEqual(identity.get("Publisher"), data["publisher"])
        self.assertEqual(identity.get("Version"), "1.3.2.0")
        for run, attempt in [(0, 1), (1, 0), (65536, 1), (1, 65536)]:
            with self.assertRaises(ValueError):
                reserved.candidate_args(data, run, attempt, self.root / "bad")

    @unittest.skipUnless(os.name == "nt", "Windows native package identity API")
    def test_windows_computes_reserved_package_family_name(self):
        data = reserved.identity()
        self.assertEqual(reserved.windows_family_name(data["name"], data["publisher"]), data["package_family_name"])

    def test_non_pe_is_refused(self):
        payload, _ = msix.prepare(self.args)
        (payload / msix.EXE).write_bytes(b"not a Windows executable")
        self.assertFalse(msix.pe_x64(payload / msix.EXE))
        with self.assertRaisesRegex(ValueError, "x64 Windows application"):
            msix.packed_candidate(payload, self.args.output / "candidate.msix", "not-a-tool")

    @unittest.skipUnless(os.name == "nt" and os.getenv("LEEWAY_TEST_MAKEAPPX") == "1",
                         "Windows SDK fixture check is opt-in")
    def test_windows_sdk_packs_and_validates_fixture(self):
        # Tiny locally compiled executable verifies manifest schema and payload packaging without
        # building or running Leeway. No code signing, trust-store modifications or uploads.
        payload, _ = msix.prepare(self.args)
        framework = Path(os.environ["WINDIR"]) / "Microsoft.NET" / "Framework64" / "v4.0.30319"
        compiler = framework / "csc.exe"
        self.assertTrue(compiler.is_file(), "Windows .NET Framework C# compiler missing")
        src = self.root / "fixture.cs"
        src.write_text("public class Fixture { public static void Main() {} }", encoding="utf-8")
        subprocess.run([str(compiler), "/nologo", "/target:exe", "/platform:x64",
                        f"/out:{payload / msix.EXE}", str(src)], check=True)
        self.assertTrue(msix.pe_x64(payload / msix.EXE))
        candidate = self.args.output / "fixture.msix"
        msix.packed_candidate(payload, candidate, msix.find_makeappx())
        self.assertTrue(candidate.is_file())
        with zipfile.ZipFile(candidate) as z:
            paths = {n.replace("\\", "/"): n for n in z.namelist()}
            manifest = ET.fromstring(z.read(paths["AppxManifest.xml"]))
            self.assertEqual(manifest.find(msix.tag(msix.F, "Identity")).get("Publisher"), self.args.publisher)
            self.assertNotIn("AppxSignature.p7x", paths)
        print("Windows SDK validated an unsigned synthetic full-trust MSIX package; not a Leeway runtime test.")


if __name__ == "__main__":
    unittest.main()
