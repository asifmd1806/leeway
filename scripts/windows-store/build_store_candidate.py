#!/usr/bin/env python3
"""Build the reserved Leeway Store identity's unsigned, non-submittable CI candidate."""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

import build_msix as msix

IDENTITY_FILE = msix.STORE / "partner-center-identity.json"


def identity() -> dict[str, str]:
    data = json.loads(IDENTITY_FILE.read_text(encoding="utf-8"))
    required = {"name", "publisher", "publisher_display_name", "display_name",
                "package_family_name", "package_sid", "store_id"}
    if set(data) != required:
        raise ValueError("Store identity file must contain exactly the reserved product fields.")
    for key, value in data.items():
        msix.text_field(value, key)
    if not re.fullmatch(re.escape(data["name"]) + r"_[0-9a-z]{13}", data["package_family_name"]):
        raise ValueError("Package family name does not match the recorded package Name.")
    if not re.fullmatch(r"S-1-15-2(?:-[0-9]+){7}", data["package_sid"]):
        raise ValueError("Invalid package SID format.")
    if not re.fullmatch(r"[A-Z0-9]{12}", data["store_id"]):
        raise ValueError("Invalid Store product ID format.")
    return data


def windows_family_name(name: str, publisher: str) -> str:
    """Ask Windows itself for the PFN; no package installation, signing or account access."""
    if os.name != "nt":
        raise ValueError("Native package family verification requires Windows.")

    class PackageId(ctypes.Structure):
        _fields_ = [("reserved", ctypes.c_uint32), ("processorArchitecture", ctypes.c_uint32),
                    ("version", ctypes.c_uint64), ("name", ctypes.c_wchar_p),
                    ("publisher", ctypes.c_wchar_p), ("resourceId", ctypes.c_wchar_p),
                    ("publisherId", ctypes.c_wchar_p)]

    api = ctypes.WinDLL("kernel32", use_last_error=True).PackageFamilyNameFromId
    api.argtypes = [ctypes.POINTER(PackageId), ctypes.POINTER(ctypes.c_uint32), ctypes.c_wchar_p]
    api.restype = ctypes.c_long
    package = PackageId(0, 9, 0, name, publisher, None, None)  # AMD64; PFN is version-independent.
    length = ctypes.c_uint32()
    result = api(ctypes.byref(package), ctypes.byref(length), None)
    if result != 122 or not length.value:
        raise ValueError(f"Windows PFN size query failed: {result}")
    buffer = ctypes.create_unicode_buffer(length.value)
    result = api(ctypes.byref(package), ctypes.byref(length), buffer)
    if result != 0:
        raise ValueError(f"Windows PFN computation failed: {result}")
    return buffer.value


def candidate_args(data: dict[str, str], run_number: int, attempt: int, output: Path) -> argparse.Namespace:
    # This is an isolated diagnostic version track, NOT a proposed Store submission version.
    # Different CI runs/retries cannot reuse a candidate package full name.
    if not (1 <= run_number <= 65535 and 1 <= attempt <= 65535):
        raise ValueError("Candidate run and attempt must be within 1..65535.")
    app_version = json.loads((msix.DESKTOP / "tauri.conf.json").read_text(encoding="utf-8"))["version"]
    args = argparse.Namespace(
        package_name=data["name"], publisher=data["publisher"],
        publisher_display_name=data["publisher_display_name"], display_name=data["display_name"],
        app_version=app_version, package_version=f"1.{run_number}.{attempt}.0", output=output,
        prepare_only=False,
    )
    msix.validate_identity(args)
    return args


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run-number", type=int, required=True)
    parser.add_argument("--attempt", type=int, required=True)
    parser.add_argument("--source-sha", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        checkout = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=msix.DESKTOP, text=True).strip()
        if not re.fullmatch(r"[0-9a-f]{40}", args.source_sha) or checkout != args.source_sha:
            raise ValueError("Candidate must be built from the exact requested commit.")
        data = identity()
        pfn = windows_family_name(data["name"], data["publisher"])
        if pfn != data["package_family_name"]:
            raise ValueError(f"Windows computed a different PFN: {pfn}")
        print(f"Windows verified reserved package family: {pfn}")
        build_args = candidate_args(data, args.run_number, args.attempt, args.output)
        payload, config = msix.prepare(build_args)
        package = msix.build(build_args, payload, config)
        with package.open("rb") as f:
            checksum = msix.digest_stream(f).hex()
        record = {
            "status": "unsigned diagnostic candidate; not for installation, distribution or submission",
            "source_sha": checkout,
            "source_app_version": build_args.app_version,
            "candidate_package_version": build_args.package_version,
            "package_family_name": pfn,
            "file": package.name, "sha256": checksum,
            "store_submission_version_verified": False,
            "runtime_install_and_certification_verified": False,
        }
        (package.parent / "candidate-provenance.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
        print(json.dumps(record, indent=2))
    except (ValueError, OSError, subprocess.CalledProcessError) as e:
        sys.exit(str(e))


if __name__ == "__main__":
    main()
