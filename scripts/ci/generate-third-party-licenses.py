#!/usr/bin/env python3
"""Generate THIRD-PARTY-LICENSES.md for every external Cargo dependency.

The script runs ``cargo metadata --locked`` and reads the license files that
ship with each crate in the local Cargo cache (crates.io packages and git
checkouts). Workspace crates (``source`` is ``None``) are skipped.

Some crates published to crates.io do not include their license files in the
package archive and only declare an SPDX expression in ``Cargo.toml``. For
those packages the script reuses the matching license text already collected
from other dependencies (for dual licenses, Apache-2.0) or constructs the
standard MIT text with the copyright holders from Cargo metadata.

Usage:
    python scripts/ci/generate-third-party-licenses.py [--output PATH]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

LICENSE_FILE_RE = re.compile(
    r"^(licen[cs]e|copying|notice)([.\-_].*)?$", re.IGNORECASE
)
EXCLUDED_FILE_RE = re.compile(r"docs?", re.IGNORECASE)

MIT_TEMPLATE = """MIT License

Copyright (c) {copyright}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""


def find_license_files(manifest_dir: Path, is_git: bool) -> list[Path]:
    search_dirs = [manifest_dir]
    if is_git:
        parent = manifest_dir
        for _ in range(3):
            parent = parent.parent
            if parent == parent.parent:
                break
            search_dirs.append(parent)

    found: list[Path] = []
    seen: set[Path] = set()
    for directory in search_dirs:
        if not directory.is_dir():
            continue
        files = sorted(
            path
            for path in directory.iterdir()
            if path.is_file()
            and LICENSE_FILE_RE.match(path.name)
            and not EXCLUDED_FILE_RE.search(path.name)
        )
        for path in files:
            resolved = path.resolve()
            if resolved not in seen:
                seen.add(resolved)
                found.append(path)
        if files and not is_git:
            return found
    return found


def read_text(path: Path) -> str:
    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        text = path.read_text(encoding="latin-1")
    lines = [
        line.rstrip()
        for line in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")
    ]
    return "\n".join(lines).strip() + "\n"


def guess_license(text: str) -> str:
    lower = text.lower()
    if "apache license" in lower and "version 2.0" in lower:
        return "Apache-2.0"
    if (
        "mozilla public license version 2.0" in lower
        or "mozilla public license, v. 2.0" in lower
    ):
        return "MPL-2.0"
    if "community data license agreement" in lower:
        return "CDLA-Permissive-2.0"
    if "cc0 1.0 universal" in lower:
        return "CC0-1.0"
    if "boost software license" in lower:
        return "BSL-1.0"
    if "university of illinois/ncsa" in lower:
        return "NCSA"
    if "unicode license" in lower or "unicode, inc. license" in lower:
        return "Unicode-3.0"
    if "this is free and unencumbered software released into the public domain" in lower:
        return "Unlicense"
    if "zero-clause bsd" in lower:
        return "0BSD"
    if (
        "permission to use, copy, modify, and/or distribute this software for any purpose with or without fee"
        in lower
    ):
        return "ISC"
    if "redistribution and use in source and binary forms" in lower:
        if "neither the name" in lower or "3. neither" in lower:
            return "BSD-3-Clause"
        return "BSD-2-Clause"
    if "permission is hereby granted, free of charge" in lower:
        return "MIT"
    if (
        "this software is provided 'as-is'" in lower
        or 'this software is provided "as-is"' in lower
    ):
        return "Zlib"
    return "Other"


def extract_copyright_lines(text: str) -> list[str]:
    lines: list[str] = []
    for line in text.split("\n"):
        stripped = line.strip()
        if re.search(r"copyright", stripped, re.IGNORECASE):
            if stripped not in lines:
                lines.append(stripped)
    return lines


def markdown_escape_cell(value: str) -> str:
    return value.replace("|", "\\|").replace("\n", " ")


def source_label(package: dict) -> str:
    repository = package.get("repository")
    if repository:
        return repository
    source = package.get("source") or ""
    if source.startswith("git+"):
        return source.split("#")[0]
    if source.startswith("registry+"):
        return "crates.io"
    return source or "-"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--output",
        default=str(Path(__file__).resolve().parents[2] / "THIRD-PARTY-LICENSES.md"),
        help="Output markdown file (default: <repo>/THIRD-PARTY-LICENSES.md)",
    )
    parser.add_argument(
        "--cargo",
        default=os.environ.get("CARGO", "cargo"),
        help="Path to the cargo executable (default: $CARGO or 'cargo')",
    )
    args = parser.parse_args()
    output = Path(args.output)

    root = Path(__file__).resolve().parents[2]
    metadata_raw = subprocess.check_output(
        [args.cargo, "metadata", "--format-version", "1", "--locked"],
        cwd=root,
        text=True,
        encoding="utf-8",
    )
    metadata = json.loads(metadata_raw)

    packages = sorted(
        (p for p in metadata["packages"] if p.get("source")),
        key=lambda p: (p["name"].lower(), p["version"], p.get("source") or ""),
    )

    texts: dict[str, int] = {}
    text_entries: list[dict] = []

    def register_text(text: str) -> int:
        digest = hashlib.sha256(text.encode("utf-8")).hexdigest()
        existing = texts.get(digest)
        if existing is not None:
            return existing
        index = len(text_entries) + 1
        texts[digest] = index
        text_entries.append(
            {
                "index": index,
                "name": guess_license(text),
                "text": text,
            }
        )
        return index

    records: list[dict] = []
    for package in packages:
        manifest_dir = Path(package["manifest_path"]).parent
        source = package.get("source") or ""
        files = find_license_files(manifest_dir, source.startswith("git+"))
        records.append({"package": package, "files": files})

    for record in records:
        package = record["package"]
        name = package["name"]
        version = package["version"]
        text_indexes: list[int] = []
        copyright_lines: list[str] = []
        notices: list[tuple[str, str]] = []
        for path in record["files"]:
            text = read_text(path)
            if path.name.lower().startswith("notice"):
                notices.append((path.name, text))
            text_indexes.append(register_text(text))
            for line in extract_copyright_lines(text):
                if line not in copyright_lines:
                    copyright_lines.append(line)
        if not copyright_lines:
            for author in package.get("authors") or []:
                if author and author not in copyright_lines:
                    copyright_lines.append(author)
        record["text_indexes"] = text_indexes
        record["copyright_lines"] = copyright_lines
        record["notices"] = notices
        record["missing"] = not record["files"]

    texts_by_name: dict[str, int] = {}
    for entry in text_entries:
        name = entry["name"]
        if name != "Other" and name not in texts_by_name:
            texts_by_name[name] = entry["index"]

    missing: list[str] = []
    for record in records:
        if not record["missing"]:
            continue
        package = record["package"]
        lic_expr = package.get("license") or "UNKNOWN"
        selected: int | None = None
        if "Apache-2.0" in lic_expr:
            selected = texts_by_name.get("Apache-2.0")
        if selected is None and "MPL-2.0" in lic_expr:
            selected = texts_by_name.get("MPL-2.0")
        if selected is None and "Zlib" in lic_expr:
            selected = texts_by_name.get("Zlib")
        if selected is None and "MIT" in lic_expr:
            holders = (
                ", ".join(record["copyright_lines"])
                if record["copyright_lines"]
                else "<copyright holders>"
            )
            selected = register_text(MIT_TEMPLATE.format(copyright=holders))
            if not record["copyright_lines"]:
                record["copyright_lines"].append(
                    "Copyright (c) <copyright holders> (not shipped with crate; see repository)"
                )
        if selected is not None:
            record["text_indexes"] = [selected]
        else:
            missing.append(f"{package['name']} {package['version']} ({lic_expr})")

    package_rows: list[str] = []
    copyright_rows: list[str] = []
    notice_rows: list[str] = []

    for record in records:
        package = record["package"]
        name = package["name"]
        version = package["version"]
        license_expr = package.get("license") or "UNKNOWN"
        text_indexes = record["text_indexes"]
        texts_cell = ", ".join(f"[text {i}](#lt-{i})" for i in text_indexes) or "-"
        package_rows.append(
            f"| `{name}` | {version} | {markdown_escape_cell(license_expr)} | "
            f"{markdown_escape_cell(source_label(package))} | {texts_cell} |"
        )
        copyright_lines = record["copyright_lines"]
        if copyright_lines:
            copyright_rows.append(f"- `{name}` `{version}`:")
            for line in copyright_lines:
                copyright_rows.append(f"  - {line}")
        for filename, text in record["notices"]:
            notice_rows.append(f"- `{name}` `{version}` ({filename}):")
            for line in text.split("\n"):
                notice_rows.append(f"  > {line}".rstrip())

    lines: list[str] = []
    lines.append("# Third-Party Licenses")
    lines.append("")
    lines.append(
        "Rabby Terminal is distributed under the MIT License (see `LICENSE`). "
        "Copyright (c) 2026 chenfengly."
    )
    lines.append("")
    lines.append(
        "This file lists the external Cargo dependencies compiled into Rabby "
        "Terminal and reproduces their license texts and copyright notices. "
        "It is generated by `scripts/ci/generate-third-party-licenses.py` from "
        "`Cargo.lock` and the local Cargo registry; regenerate it whenever "
        "dependencies change."
    )
    lines.append("")
    lines.append(
        "> Note: dependencies under MPL-2.0 (for example `serialport` and its "
        "transitive dependencies) are used unmodified. Their license text is "
        "reproduced below. The Apache-2.0 license text and notices for Apache-2.0 "
        "components (such as `gpui-kit`, `gpui`, `alacritty_terminal`, `russh`, "
        "`rmcp`) are reproduced below as required by Apache-2.0 section 4."
    )
    lines.append("")
    lines.append(
        "> Note: a few crates published on crates.io do not ship license files "
        "in their package archive. For those entries the matching SPDX license "
        "text is reproduced from the other dependencies (Apache-2.0 for dual "
        "licenses) or constructed from the standard MIT text, with copyright "
        "holders taken from Cargo metadata; see the repository link for details."
    )
    lines.append("")
    lines.append("## Package index")
    lines.append("")
    lines.append(f"{len(packages)} external packages (all supported target platforms).")
    lines.append("")
    lines.append("| Package | Version | License | Source | License texts |")
    lines.append("| --- | --- | --- | --- | --- |")
    lines.extend(package_rows)
    lines.append("")

    lines.append("## Copyright notices")
    lines.append("")
    if copyright_rows:
        lines.extend(copyright_rows)
    else:
        lines.append("_No copyright lines found in package metadata._")
    lines.append("")

    lines.append("## NOTICE files")
    lines.append("")
    if notice_rows:
        lines.extend(notice_rows)
    else:
        lines.append("_No NOTICE files were found in dependency packages._")
    lines.append("")

    lines.append("## License texts")
    lines.append("")
    for entry in text_entries:
        lines.append(f'<a id="lt-{entry["index"]}"></a>')
        lines.append("")
        lines.append(f"### License text {entry['index']} — {entry['name']}")
        lines.append("")
        lines.append("````text")
        lines.append(entry["text"].rstrip("\n"))
        lines.append("````")
        lines.append("")

    output.write_text("\n".join(lines).rstrip() + "\n", encoding="utf-8")

    print(
        f"Wrote {output} with {len(packages)} packages and "
        f"{len(text_entries)} unique license texts."
    )
    if missing:
        print(
            f"Warning: no license text could be resolved for {len(missing)} packages:",
            file=sys.stderr,
        )
        for item in missing[:20]:
            print(f"  - {item}", file=sys.stderr)
        if len(missing) > 20:
            print(f"  ... and {len(missing) - 20} more", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
