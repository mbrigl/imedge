#!/usr/bin/env python3
"""Writes the licence notices of the crates a release binary links.

It carries clause 4 of OPS-node-and-hub-released-apart.

packaging/release.sh runs it once per archive. For each program, given as <package> or
<package>+<feature>, it asks 'cargo tree' for the crates the program links for the target: the
normal dependencies, without proc-macros and build dependencies, which run at build time and are
not shipped. It leaves out the crates of this workspace under crates/, whose licence is LICENSE,
but keeps a workspace member outside crates/, such as a copy under vendor/. For every other crate
it copies the licence files from the crate's source directory, as 'cargo metadata' names it:
every file whose name starts with LICENSE, LICENCE, COPYING, COPYRIGHT, NOTICE, or UNLICENSE, and
every file in a directory so named, such as LICENSES/. A crate without such a file is refused, so
that no crate ships without its notice. Each distinct text is printed once, under the list of the
crates that carry it.

The Rust standard library is noticed by COPYRIGHT-library.html of the toolchain; the musl C library
and libunwind, which the musl targets link statically, by musl-COPYRIGHT and libunwind-LICENSE.TXT
of packaging/licenses/. release.sh copies them beside this file's output. Run it in the
repository, whose workspace cargo reads.

Usage:
    packaging/notices.py <target> <program>... > THIRD-PARTY-LICENSES.md

Exit code 0 once the notices are written, 1 when cargo fails or a crate has no licence file, 2 on
a wrong argument.
"""

import hashlib
import json
import os
import re
import subprocess
import sys

LICENCE_FILE = re.compile(r"^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)", re.IGNORECASE)
TREE_LINE = re.compile(r"^(\S+) v(\S+)")


def cargo(*args):
    """The standard output of one cargo command, which exits 1 when cargo fails."""
    result = subprocess.run(["cargo", *args], capture_output=True, text=True, check=False)
    if result.returncode != 0:
        sys.stderr.write(result.stderr)
        sys.exit(f"notices.py: cargo {' '.join(args)} failed")
    return result.stdout


def linked(target, program):
    """The (name, version) of every crate the program links for the target."""
    package, _, feature = program.partition("+")
    args = ["tree", "--locked", "-q", "-e", "normal,no-proc-macro", "--target", target,
            "-p", package, "--prefix", "none", "--format", "{p}"]
    if feature:
        args += ["--features", feature]
    crates = set()
    for line in cargo(*args).splitlines():
        match = TREE_LINE.match(line)
        if match:
            crates.add((match.group(1), match.group(2)))
    return crates


def licence_files(directory):
    """The licence files of a crate, relative to its directory: each file whose name the pattern
    matches, and each file below a directory whose name it matches, such as LICENSES/."""
    files = []
    for name in sorted(os.listdir(directory)):
        path = os.path.join(directory, name)
        if not LICENCE_FILE.match(name):
            continue
        if os.path.isfile(path):
            files.append(name)
        elif os.path.isdir(path):
            for below, _, names in sorted(os.walk(path)):
                files += sorted(os.path.relpath(os.path.join(below, n), directory) for n in names)
    return files


def main(argv):
    if len(argv) < 3:
        sys.stderr.write("usage: packaging/notices.py <target> <program>...\n")
        return 2
    target, programs = argv[1], argv[2:]
    metadata = json.loads(cargo("metadata", "--locked", "--format-version", "1"))
    members = set(metadata["workspace_members"])
    workspace_crates = os.path.join(metadata["workspace_root"], "crates") + os.sep
    packages = {(p["name"], p["version"]): p for p in metadata["packages"]}

    crates = set()
    for program in programs:
        crates |= linked(target, program)

    texts = {}  # digest -> (text, [crate lines])
    for key in sorted(crates):
        package = packages.get(key)
        if package is None:
            sys.exit(f"notices.py: cargo metadata does not know the crate {key[0]} {key[1]}")
        if package["id"] in members and package["manifest_path"].startswith(workspace_crates):
            continue
        directory = os.path.dirname(package["manifest_path"])
        files = licence_files(directory)
        if not files:
            sys.exit(f"notices.py: the crate {key[0]} {key[1]} ({package['license']}) has no"
                     f" licence file in {directory}")
        for name in files:
            with open(os.path.join(directory, name), encoding="utf-8", errors="replace") as f:
                text = f.read().strip()
            digest = hashlib.sha256(text.encode()).hexdigest()
            entry = texts.setdefault(digest, (text, []))
            entry[1].append(f"{key[0]} {key[1]} ({package['license']}), {name}")

    out = sys.stdout
    out.write("# Third-party licences\n\n")
    out.write(f"The licence notices of the crates that {', '.join(programs)} link for {target},"
              " each text once, under the crates that carry it. The Rust standard library is"
              " noticed by rust-library-COPYRIGHT.html, musl by musl-COPYRIGHT, and libunwind by"
              " libunwind-LICENSE.TXT, beside this file.\n")
    for text, owners in sorted(texts.values(), key=lambda entry: entry[1][0]):
        out.write("\n---\n\n")
        out.write("".join(f"- {owner}\n" for owner in owners))
        out.write("\n```text\n" + text.replace("```", "'''") + "\n```\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
