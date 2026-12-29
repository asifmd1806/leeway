#!/usr/bin/env python3
"""Prepare a Windows Store-only MSIX candidate. Never signs, uploads or publishes a package."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parents[2]
DESKTOP = ROOT / "apps" / "desktop"
STORE = DESKTOP / "store"
TARGET = "x86_64-pc-windows-msvc"
EXE = "leeway-desktop.exe"
F = "http://schemas.microsoft.com/appx/manifest/foundation/windows10"
UAP = "http://schemas.microsoft.com/appx/manifest/uap/windows10"
RESCAP = "http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
LOGOS = {
    "StoreLogo.png": (50, 50),
    "Square44x44Logo.png": (44, 44),
    "Square150x150Logo.png": (150, 150),
}
ET.register_namespace("", F)
ET.register_namespace("uap", UAP)
ET.register_namespace("rescap", RESCAP)


def tag(namespace: str, local: str) -> str:
    return f"{{{namespace}}}{local}"


def text_field(value: str, field: str) -> str:
    if not value or not value.isprintable() or value != value.strip() or "<" in value or ">" in value:
        raise ValueError(f"{field} must be a nonempty exact Partner Center identity value, not a placeholder.")
    return value


def version_parts(value: str, length: int) -> list[int]:
    if not re.fullmatch(r"(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){" + str(length - 1) + "}", value):
        raise ValueError(f"Expected {length} version components, got {value!r}.")
    parts = [int(n) for n in value.split(".")]
    if any(n > 65535 for n in parts):
        raise ValueError("Version components must be within 0..65535.")
    return parts


def validate_identity(args: argparse.Namespace) -> None:
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9.-]{2,49}", args.package_name):
        raise ValueError("Package identity Name must be the exact 3–50 character Partner Center package name.")
    text_field(args.publisher, "Publisher")
    if not re.search(r"(?:^|,)\s*CN\s*=", args.publisher, re.IGNORECASE):
        raise ValueError("Publisher must be the exact X.500 distinguished name from Partner Center, including CN=.")
    for name in ["publisher_display_name", "display_name"]:
        text_field(getattr(args, name), name)
    version_parts(args.app_version, 3)
    p = version_parts(args.package_version, 4)
    if p[0] == 0 or p[-1] != 0:
        raise ValueError("Store package version must have a nonzero first component and reserved revision 0.")


def build_manifest(args: argparse.Namespace) -> ET.ElementTree:
    validate_identity(args)
    pkg = ET.Element(tag(F, "Package"), {"IgnorableNamespaces": "uap rescap"})
    ET.SubElement(pkg, tag(F, "Identity"), {
        "Name": args.package_name,
        "Publisher": args.publisher,
        "Version": args.package_version,
        "ProcessorArchitecture": "x64",
    })
    props = ET.SubElement(pkg, tag(F, "Properties"))
    ET.SubElement(props, tag(F, "DisplayName")).text = args.display_name
    ET.SubElement(props, tag(F, "PublisherDisplayName")).text = args.publisher_display_name
    ET.SubElement(props, tag(F, "Logo")).text = r"Assets\StoreLogo.png"
    dep = ET.SubElement(pkg, tag(F, "Dependencies"))
    # Initial testing scope is Windows 11 x64 with system Evergreen WebView2.
    # Confirm the actual supported/validated build range before submission.
    ET.SubElement(dep, tag(F, "TargetDeviceFamily"), {
        "Name": "Windows.Desktop",
        "MinVersion": "10.0.22000.0",
        "MaxVersionTested": "10.0.22000.0",
    })
    resources = ET.SubElement(pkg, tag(F, "Resources"))
    ET.SubElement(resources, tag(F, "Resource"), {"Language": "en-us"})
    apps = ET.SubElement(pkg, tag(F, "Applications"))
    app = ET.SubElement(apps, tag(F, "Application"), {
        "Id": "Leeway", "Executable": EXE, "EntryPoint": "Windows.FullTrustApplication",
    })
    ET.SubElement(app, tag(UAP, "VisualElements"), {
        "DisplayName": args.display_name,
        "Description": "Leeway desktop agent workspace",
        "BackgroundColor": "transparent",
        "Square150x150Logo": r"Assets\Square150x150Logo.png",
        "Square44x44Logo": r"Assets\Square44x44Logo.png",
    })
    caps = ET.SubElement(pkg, tag(F, "Capabilities"))
    ET.SubElement(caps, tag(RESCAP, "Capability"), {"Name": "runFullTrust"})
    ET.indent(pkg)
    return ET.ElementTree(pkg)


def png_size(path: Path) -> tuple[int, int]:
    with path.open("rb") as f:
        head = f.read(24)
    if len(head) != 24 or head[:8] != b"\x89PNG\r\n\x1a\n" or head[12:16] != b"IHDR":
        raise ValueError(f"Not a PNG image: {path}")
    return struct.unpack(">II", head[16:24])


def prepare(args: argparse.Namespace) -> tuple[Path, Path]:
    manifest = build_manifest(args)
    # Fresh output: never overwrite prior candidates or reuse ordinary installer artifacts.
    out = Path(args.output).resolve()
    if out.exists():
        raise ValueError(f"Output already exists: {out}; choose a new candidate directory.")
    out.mkdir(parents=True)
    payload = out / "payload"
    (payload / "Assets").mkdir(parents=True)
    for name, size in LOGOS.items():
        src = STORE / "assets" / name
        if png_size(src) != size:
            raise ValueError(f"{name} does not have the required {size[0]}x{size[1]} dimensions.")
        shutil.copyfile(src, payload / "Assets" / name)
    manifest.write(payload / "AppxManifest.xml", encoding="utf-8", xml_declaration=True)
    profile = json.loads((STORE / "tauri.store.conf.json").read_text(encoding="utf-8"))
    # Defense in depth: the explicit Rust Store feature also disables the updater even if a config
    # is mis-merged. Refuse to compile if the Store-only profile is ever accidentally changed.
    if (profile.get("bundle", {}).get("active") is not False
            or profile["bundle"].get("createUpdaterArtifacts") is not False
            or profile.get("plugins", {}).get("updater") != {"pubkey": "", "endpoints": []}):
        raise ValueError("Store profile must disable installer bundling and all GitHub updater inputs.")
    profile["version"] = args.app_version
    config = out / "store-tauri-config.json"
    config.write_text(json.dumps(profile, indent=2) + "\n", encoding="utf-8")
    return payload, config


def find_makeappx() -> str:
    direct = shutil.which("MakeAppx.exe")
    if direct:
        return direct
    kits = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Windows Kits" / "10" / "bin"
    candidates = [p / "x64" / "MakeAppx.exe" for p in kits.glob("10.*")]
    candidates = [p for p in candidates if p.is_file()]
    if not candidates:
        raise ValueError("Windows SDK MakeAppx.exe (x64) is required; install the Windows 10/11 SDK.")
    return str(max(candidates, key=lambda p: tuple(int(v) for v in p.parent.parent.name.split("."))))


def pe_x64(path: Path) -> bool:
    try:
        with path.open("rb") as f:
            if f.read(2) != b"MZ":
                return False
            f.seek(0x3C)
            offset = struct.unpack("<I", f.read(4))[0]
            f.seek(offset)
            return f.read(6) == b"PE\0\0\x64\x86"
    except (OSError, struct.error):
        return False


def run(cmd: list[str], *, cwd: Path, env: dict[str, str] | None = None) -> None:
    subprocess.run(cmd, cwd=cwd, env=env, check=True)


def digest_stream(stream) -> bytes:
    sha = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        sha.update(chunk)
    return sha.digest()


def packed_candidate(payload: Path, output: Path, makeappx: str) -> None:
    if output.exists() or not pe_x64(payload / EXE):
        raise ValueError("Expected a fresh x64 Windows application binary and no existing package.")
    # Do not pass /nv: the Windows SDK's schema/manifest validation is required.
    run([makeappx, "pack", "/d", str(payload), "/p", str(output)], cwd=payload.parent)
    with zipfile.ZipFile(output) as z:
        expected = {"AppxManifest.xml", "AppxBlockMap.xml", EXE, "[Content_Types].xml"}
        expected.update(f"Assets/{name}" for name in LOGOS)
        paths = {n.replace("\\", "/"): n for n in z.namelist()}
        if not expected <= paths.keys() or "AppxSignature.p7x" in paths:
            raise ValueError("MSIX is missing required files or has an unexpected pre-existing signature.")
        # Check the bytes that were packed, not just the output filename.
        for name in [EXE, *[f"Assets/{n}" for n in LOGOS]]:
            with (payload / Path(name)).open("rb") as f, z.open(paths[name]) as packed:
                local = digest_stream(f)
                actual = digest_stream(packed)
            if actual != local:
                raise ValueError(f"MSIX payload verification failed: {name}")


def build(args: argparse.Namespace, payload: Path, config: Path) -> Path:
    if os.name != "nt":
        raise ValueError("Actual MSIX packaging requires Windows with MSVC, Tauri prerequisites and Windows SDK.")
    npm = shutil.which("npm.cmd")
    tauri = shutil.which("tauri")
    if not npm or not tauri:
        raise ValueError("Install Node.js/npm and Tauri CLI v2 on PATH before running the Store build.")
    makeappx = find_makeappx()
    env = dict(os.environ)
    for name in ("TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "TAURI_CONFIG",
                 "UPDATER_PUBKEY", "UPDATER_ENABLED"):
        env.pop(name, None)
    # No reuse of a binary compiled with a GitHub updater public key or regular installer startup behavior.
    env["CARGO_TARGET_DIR"] = str(payload.parent / "target")
    # Match the direct release build: daemon and remote-host handshake identify the application version.
    env["LEEWAY_RELEASE"] = args.app_version
    run([npm, "ci"], cwd=DESKTOP / "ui", env=env)
    run([npm, "run", "build"], cwd=DESKTOP / "ui", env=env)
    run([tauri, "build", "--target", TARGET, "--features", "store-msix", "--no-bundle",
         "--config", str(config)], cwd=DESKTOP, env=env)
    exe = Path(env["CARGO_TARGET_DIR"]) / TARGET / "release" / EXE
    if not pe_x64(exe):
        raise ValueError("Tauri Store build did not produce an x64 Windows application binary.")
    shutil.copyfile(exe, payload / EXE)
    candidate = payload.parent / f"Leeway_{args.package_version}_x64.msix"
    packed_candidate(payload, candidate, makeappx)
    return candidate


def arguments() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--package-name", required=True, help="Exact Partner Center Package/Identity Name")
    p.add_argument("--publisher", required=True, help="Exact Partner Center Package/Identity Publisher")
    p.add_argument("--publisher-display-name", required=True, help="Exact PublisherDisplayName")
    p.add_argument("--display-name", required=True, help="Reserved product display name")
    p.add_argument("--app-version", required=True, help="Tauri three-component application version")
    p.add_argument("--package-version", required=True, help="Monotonic four-component Store version ending in .0")
    p.add_argument("--output", required=True, help="A new candidate directory; never overwritten")
    p.add_argument("--prepare-only", action="store_true", help="Create only manifest, icons and profile; no build/package")
    return p


def main() -> None:
    args = arguments().parse_args()
    if not args.prepare_only and os.name != "nt":
        sys.exit("Actual packaging requires a Windows build machine; use --prepare-only to inspect the scaffold.")
    try:
        payload, config = prepare(args)
        if args.prepare_only:
            print(f"Prepared manifest and Store-only Tauri configuration in {payload.parent}; no MSIX produced.")
        else:
            print(f"Unsigned MSIX candidate (not Store-certified): {build(args, payload, config)}")
    except (ValueError, OSError, subprocess.CalledProcessError) as e:
        sys.exit(str(e))


if __name__ == "__main__":
    main()
