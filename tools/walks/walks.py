#!/usr/bin/env python3
"""Captures SNMP walks of a device and anonymises them into snmprec files the simulator replays.

  walks.py capture --profile PROFILE --name NAME --credentials FILE [options] [-- OPTIONS] AGENT
  walks.py anonymise [options] --out DIR WALK.snmprec...

capture walks the agent with snmpbulkwalk of net-snmp, the default context and each SNMP context
the profile's context scenarios name (cContextMappingTable, mplsL3VpnVrfTable, fgVdTable), one
file each: NAME.snmprec and NAME@CONTEXT.snmprec. It leaves out the large route and NLRI tables
of checklist.toml. The raw walks go to --raw (default .scratch/walks/raw, which git ignores) and
hold everything the device answered: they never leave that directory. capture then anonymises
them into --out (default .scratch/walks/out) and prints the report. A raw walk of a context is
named NAME@x<hex>.snmprec, the context's octets in hexadecimal, so that no context name becomes a
path.

anonymise does the second half on walks already captured, such as walks taken with another tool:
NAME.snmprec and NAME@CONTEXT.snmprec, or NAME@x<hex>.snmprec; a context with '/', NUL, or '..'
is refused.

Credentials never stand on a command line. --credentials names a file only its owner can read
(mode 0600) in the syntax of net-snmp's snmp.conf: defVersion, defCommunity, or defSecurityName,
defSecurityLevel, defAuthType, defAuthPassphrase, defPrivType, defPrivPassphrase. Without it the
environment gives them: WALKS_COMMUNITY for SNMPv2c, or WALKS_USER, WALKS_LEVEL, WALKS_AUTH_TYPE,
WALKS_AUTH, WALKS_PRIV_TYPE, and WALKS_PRIV for SNMPv3. The tool writes them into a temporary
snmp.conf of mode 0600 and runs net-snmp with SNMPCONFPATH pointing at it; the options after --
may set anything but a credential (-c, -u, -A, -X, and their keys are refused). Every credential
counts as a secret: the anonymisation removes it wherever it stands, and the map never holds it.

The anonymisation:
  - drops the subtrees of the checklist that hold secrets or personal data (entLogicalCommunity,
    hrSWRunParameters, NET-SNMP-EXTEND-MIB, net-snmp's logging and VACM tables, the SNMP engine's
    users, communities, and targets);
  - maps IPv4 addresses to 192.0.2.0/24, 198.51.100.0/24, and 203.0.113.0/24 (RFC 5737), then to
    198.18.0.0/15 (RFC 2544) with a warning, and fails when that is exhausted; IPv6 addresses to
    2001:db8::/32 (RFC 3849) keeping each /64 apart; AS numbers to 64496-64511 and 65536-65551
    (RFC 5398); a MAC address keeps its vendor's prefix where it is globally administered and
    becomes one of 00:00:5e:00:53:xx (RFC 7042) where it is locally administered, whose first
    octets are random; the same original always gets the same replacement, in a value, in text,
    and in an OID index; a MAC address found elsewhere is replaced in text also where it is
    spelled as twelve hex digits without separators;
  - keeps what identifies nothing: 0.0.0.0, 127.0.0.0/8, broadcast, netmasks, multicast, ::, ::1;
  - replaces names, serial numbers, and the user names and path components below a home
    directory (/home/NAME/..., /Users/NAME/..., /root/...) with text of the same length, so that
    an index that holds one keeps its shape; descriptions are replaced in their own columns;
  - replaces every secret, the credentials and each --secret, wherever it stands;
  - rewrites only the index part of an OID: after the entry of a table whose index the
    scenarios or the checklist declare, or else after the column the walk shows, where two columns
    of one table hold the same index;
  - then searches the result for every original it replaced and refuses to write anything when
    one remains, naming where; in an OID whose index part it cannot place, it searches everything
    after the shortest column; it may then refuse an address the column's own arcs spell, and the
    report names the table, whose index the checklist then declares.

Curation, before the anonymisation, for a walk that is to enter the repository (each named in
the report): --keep-processes NAME,... keeps only those rows of hrSWRunTable and hrSWRunPerfTable;
--drop-mounts PREFIX,... drops the rows of hrStorageTable, hrFSTable, and dskTable whose path
starts with a prefix; --keep-installed N keeps the first N rows of hrSWInstalledTable;
--neutral-kernel writes the kernel release and build of sysDescr as 6.1.0 and #1 SMP wherever they
stand; --replace-text OLD=NEW replaces other text, such as a processor's model.

The map of originals to replacements (--map, default .scratch/walks/map.json) holds originals and
stays local; the tool writes it, the walks, and the report with mode 0600 into directories of
mode 0700. It makes the replacements consistent across devices: two routers that peer with each
other name each other's address the same way. The report names what was dropped, curated, and
replaced, the text of vendor subtrees no rule covers, and any leak; it holds no original. Review
it and the anonymised walk before either enters the repository.
"""

from __future__ import annotations

import argparse
import ipaddress
import json
import os
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CHECKLIST = Path(__file__).resolve().parent / "checklist.toml"

Oid = tuple[int, ...]

# The tags of snmprec, the BER tags of SNMP in decimal.
INTEGER, OCTETS, NULL, OID, IPADDRESS = "2", "4", "5", "6", "64"
COUNTER32, GAUGE32, TIMETICKS, OPAQUE, COUNTER64 = "65", "66", "67", "68", "70"
NUMBERS = {INTEGER, COUNTER32, GAUGE32, TIMETICKS, COUNTER64}
BYTES = {OCTETS, OPAQUE, IPADDRESS}

# The column of a table stands no earlier than here: 1.3.6.1.X.Y.Z.1.C.
COLUMN_START = 8
# A name, serial number, or secret this long or longer is also replaced, and searched for, inside
# other text.
INSIDE = 4
INSIDE_CATEGORIES = ("name", "serial", "secret")

AS_TRANS = 23456


def parse_oid(text: str) -> Oid:
    return tuple(int(a) for a in text.strip().lstrip(".").split("."))


def dotted(oid: Oid) -> str:
    return ".".join(map(str, oid))


def under(oid: Oid, root: Oid) -> bool:
    return oid[: len(root)] == root


@dataclass
class Line:
    oid: Oid
    tag: str
    value: object  # int, bytes, or an Oid; None for NULL


# ---------------------------------------------------------------------------------------------
# snmprec


def printable(data: bytes) -> bool:
    return (
        all(0x20 <= b < 0x7F for b in data)
        and data[:1] != b" "
        and data[-1:] != b" "
    )


def read_snmprec(text: str) -> list[Line]:
    lines = []
    for number, raw in enumerate(text.splitlines(), 1):
        if not raw.strip():
            continue
        try:
            oid, tag, value = raw.split("|", 2)
            lines.append(Line(parse_oid(oid), *_snmprec_value(tag, value)))
        except ValueError as error:
            raise ValueError(f"line {number} of the walk does not read: {error}") from None
    return lines


def _snmprec_value(tag: str, value: str) -> tuple[str, object]:
    hexed = tag.endswith("x")
    tag = tag.removesuffix("x")
    if tag in NUMBERS:
        return tag, int(value)
    if tag == OID:
        return tag, parse_oid(value)
    if tag == NULL:
        return tag, None
    if tag == IPADDRESS and not hexed:
        return tag, ipaddress.IPv4Address(value).packed
    if tag in BYTES:
        return tag, bytes.fromhex(value) if hexed else value.encode()
    raise ValueError(f"the tag {tag} is none of snmprec")


def write_snmprec(lines: list[Line]) -> str:
    out = []
    for line in sorted(lines, key=lambda l: l.oid):
        tag, value = line.tag, line.value
        if tag in NUMBERS:
            text = str(value)
        elif tag == OID:
            text = dotted(value)
        elif tag == NULL:
            text = ""
        elif tag == IPADDRESS:
            text = str(ipaddress.IPv4Address(value))
        elif printable(value) and tag == OCTETS:
            text = value.decode()
        else:
            tag, text = tag + "x", value.hex()
        out.append(f"{dotted(line.oid)}|{tag}|{text}\n")
    return "".join(out)


# ---------------------------------------------------------------------------------------------
# The output of net-snmp, as `snmpbulkwalk -On -Oe -Ot -Ox` prints it.

SKIPPED = ("No Such Object", "No Such Instance", "No more variables")


def read_netsnmp(text: str) -> list[Line]:
    varbinds: list[list[str]] = []
    for raw in text.splitlines():
        if re.match(r"^\.?\d+(\.\d+)+ = ", raw):
            oid, value = raw.split(" = ", 1)
            varbinds.append([oid, value])
        elif varbinds and raw.strip():
            # A long Hex-STRING continues on the next lines.
            varbinds[-1][1] += " " + raw.strip()
    lines = []
    for oid, value in varbinds:
        parsed = _netsnmp_value(value.strip())
        if parsed is not None:
            lines.append(Line(parse_oid(oid), *parsed))
    return lines


def _hex_bytes(text: str) -> bytes:
    return bytes(int(h, 16) for h in re.findall(r"\b[0-9A-Fa-f]{2}\b", text))


def _netsnmp_value(value: str) -> tuple[str, object] | None:
    if value.startswith(SKIPPED):
        return None
    wrong = re.match(r"^Wrong Type \(should be [^)]*\): (.*)$", value)
    if wrong:
        value = wrong.group(1)
    if value == '""':
        return OCTETS, b""
    if re.fullmatch(r"-?\d+", value):  # -Ot prints a TimeTicks as the bare number
        return TIMETICKS, int(value)
    kind, _, rest = value.partition(": ")
    rest = rest.strip()
    if kind in ("Hex-STRING", "BITS"):
        return OCTETS, _hex_bytes(rest.split("  ")[0] if kind == "BITS" else rest)
    if kind == "STRING":
        return OCTETS, rest.strip('"').encode()
    if kind == "INTEGER":
        return INTEGER, int(re.search(r"-?\d+", rest).group())
    if kind in ("Counter32", "Gauge32", "Counter64", "Timeticks", "UInteger32"):
        tag = {"Counter32": COUNTER32, "Counter64": COUNTER64, "Timeticks": TIMETICKS}
        return tag.get(kind, GAUGE32), int(re.search(r"\d+", rest).group())
    if kind == "OID":
        return OID, parse_oid(rest)
    if kind == "IpAddress":
        return IPADDRESS, ipaddress.IPv4Address(rest).packed
    if kind == "Network Address":
        return IPADDRESS, _hex_bytes(rest.replace(":", " "))
    if value == "NULL":
        return NULL, None
    if kind == "Opaque":
        sub, _, number = rest.partition(": ")
        if sub == "Float":
            return OPAQUE, b"\x9f\x78\x04" + struct.pack(">f", float(number))
        if sub == "Double":
            return OPAQUE, b"\x9f\x79\x08" + struct.pack(">d", float(number))
        return OPAQUE, _hex_bytes(rest)
    raise ValueError(f"net-snmp printed a value this tool does not read: {kind}")


# ---------------------------------------------------------------------------------------------
# ---------------------------------------------------------------------------------------------
# The checklist, with what the scenarios add to it.


@dataclass
class Checklist:
    large: list[tuple[Oid, str]] = field(default_factory=list)
    drop: list[tuple[Oid, str]] = field(default_factory=list)
    replace: dict[Oid, tuple[str, str]] = field(default_factory=dict)
    index: dict[Oid, tuple[list[str], str]] = field(default_factory=dict)
    # The tables that name SNMP contexts: the scenario, its column, and whether the name is
    # the column's index (a string) or its value.
    contexts: list[tuple[str, Oid, str]] = field(default_factory=list)

    def category(self, oid: Oid) -> str | None:
        for length in range(len(oid), 0, -1):
            rule = self.replace.get(oid[:length])
            if rule:
                return rule[0]
        return None

    def entry(self, oid: Oid) -> tuple[Oid, list[str]] | None:
        for length in range(len(oid) - 2, 0, -1):
            rule = self.index.get(oid[:length])
            if rule:
                return oid[:length], rule[0]
        return None

    def dropped_by(self, oid: Oid) -> int | None:
        for i, (root, _) in enumerate(self.drop):
            if under(oid, root):
                return i
        return None


CATEGORIES = ("name", "description", "serial", "address", "as", "mac", "lldp-id", "engine-id")
KINDS = (
    "integer", "ipv4", "string", "implied", "inet-address", "inet-address-by-type", "mac",
    "engine-id",
)


def load_checklist(path: Path = CHECKLIST, scenarios: Path = ROOT / "scenarios") -> Checklist:
    data = tomllib.loads(path.read_text())
    checklist = Checklist()
    checklist.large = [(parse_oid(e["oid"]), e["name"]) for e in data.get("large", [])]
    checklist.drop = [(parse_oid(e["oid"]), e["name"]) for e in data.get("drop", [])]
    for e in data.get("replace", []):
        if e["category"] not in CATEGORIES:
            raise ValueError(f"checklist: the category {e['category']} of {e['oid']}")
        checklist.replace[parse_oid(e["oid"])] = (e["category"], e["name"])
    for e in data.get("index", []):
        if any(k not in KINDS for k in e["kinds"]):
            raise ValueError(f"checklist: a kind of the index of {e['oid']}")
        checklist.index[parse_oid(e["oid"])] = (e["kinds"], e["name"])
    for file in sorted(scenarios.glob("*.toml")):
        _add_scenario(checklist, tomllib.loads(file.read_text()))
    return checklist


def _add_scenario(checklist: Checklist, scenario: dict) -> None:
    name = scenario["name"]
    if scenario.get("source", {}).get("protocol") != "snmp":
        return
    fields = scenario.get("fields", [])
    kinds = [part["kind"] for part in scenario.get("index", [])]
    for f in fields:
        raw = f.get("raw")
        if not raw or not re.fullmatch(r"\d+(\.\d+)+", raw):
            continue  # a field of the index or of another field
        column = parse_oid(raw)
        conversion = f.get("conversion")
        category = None
        if conversion in ("ipv4", "inet-address"):
            category = "address"
        elif conversion == "mac-address":
            category = "mac"
        elif f["name"] in ("local_as", "remote_as"):
            category = "as"
        if category and column not in checklist.replace:
            checklist.replace[column] = (category, f"{f['name']} of the scenario {name}")
        if kinds and column[:-1] not in checklist.index:
            checklist.index[column[:-1]] = (kinds, f"the index of the scenario {name}")
    if any(r.get("type") == "snmp_context" for r in scenario.get("records", [])):
        index = scenario.get("index", [])
        by_field = {f["name"]: f for f in fields}
        probe = parse_oid(scenario["probe"])
        if index and index[0]["name"] == "snmp_context":
            checklist.contexts.append((name, probe, "index"))
        elif "snmp_context" in by_field:
            checklist.contexts.append((name, parse_oid(by_field["snmp_context"]["raw"]), "value"))


def context_names(checklist: Checklist, scenarios: list[str], lines: list[Line]) -> list[bytes]:
    """The SNMP contexts the walk of the default context names, by the profile's scenarios."""
    names: set[bytes] = set()
    for scenario, column, where in checklist.contexts:
        if scenario not in scenarios:
            continue
        for line in lines:
            if not under(line.oid, column) or len(line.oid) <= len(column):
                continue
            if where == "value" and isinstance(line.value, bytes):
                names.add(line.value)
            elif where == "index":
                index = line.oid[len(column):]
                if index[0] == len(index) - 1 and all(a < 256 for a in index[1:]):
                    names.add(bytes(index[1:]))
    return sorted(n for n in names if n)


# ---------------------------------------------------------------------------------------------
# Addresses and other patterns


def _contiguous_mask(packed: bytes) -> bool:
    n = int.from_bytes(packed, "big")
    inverted = ~n & 0xFFFFFFFF
    return inverted & (inverted + 1) == 0


V4_DOC = [ipaddress.ip_network(n) for n in ("192.0.2.0/24", "198.51.100.0/24", "203.0.113.0/24")]
V4_OVERFLOW = ipaddress.ip_network("198.18.0.0/15")
V6_DOC = ipaddress.ip_network("2001:db8::/32")
V4_LOOPBACK = ipaddress.ip_network("127.0.0.0/8")
MAC_DOC = bytes.fromhex("00005e0053")  # RFC 7042, 00:00:5e:00:53:00 to ff


def kept_address(packed: bytes) -> bool:
    """Addresses that identify nothing and stay: the unspecified, the loopback, broadcast,
    netmasks, multicast, and the documentation ranges themselves."""
    if len(packed) == 4:
        a = ipaddress.IPv4Address(packed)
        return (
            _contiguous_mask(packed)
            or a in V4_LOOPBACK
            or a.is_multicast
            or any(a in n for n in V4_DOC)
        )
    a = ipaddress.IPv6Address(packed)
    return a.is_unspecified or a.is_loopback or a.is_multicast or a in V6_DOC


def kept_mac(packed: bytes) -> bool:
    return not any(packed) or packed == b"\xff" * 6 or bool(packed[0] & 1)


# An AS number written in text, such as "AS 65010" or "as65010".
AS_TEXT = re.compile(r"\b(AS ?)(\d+)\b", re.IGNORECASE)

# A path below a home directory: the user's name and each component below it.
HOME = re.compile(rb"/(?:home|Users)((?:/[^/\s\x00]+)+)|/root((?:/[^/\s\x00]+)+)")

# A MAC address written in text: 00:16:3e:00:01:02, 00-16-3e-00-01-02, or 0016.3e00.0102.
TEXT_MAC = re.compile(
    r"(?<![\w:.\-])([0-9A-Fa-f]{2}([:\-])(?:[0-9A-Fa-f]{2}\2){4}[0-9A-Fa-f]{2}"
    r"|[0-9A-Fa-f]{4}\.[0-9A-Fa-f]{4}\.[0-9A-Fa-f]{4})(?![\w:.\-])"
)

TEXT_V4 = re.compile(r"(?<![\w.\-+~:])(\d{1,3}(?:\.\d{1,3}){3})(?![\w.\-+~:])")
TEXT_V6 = re.compile(r"(?<![\w.:\-])([0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,7})(?![\w.:\-])")


def text_addresses(text: str) -> list[tuple[tuple[int, int], bytes]]:
    """The addresses written in text, each with where it stands."""
    found = []
    for pattern in (TEXT_V4, TEXT_V6):
        for match in pattern.finditer(text):
            try:
                found.append((match.span(1), ipaddress.ip_address(match.group(1)).packed))
            except ValueError:
                pass
    return sorted(found)


def text_macs(text: str) -> list[tuple[tuple[int, int], bytes]]:
    found = []
    for match in TEXT_MAC.finditer(text):
        found.append((match.span(1), bytes.fromhex(re.sub(r"[:.\-]", "", match.group(1)))))
    return found


def home_components(value: bytes) -> list[bytes]:
    """The user's name and the components below a home directory in the text."""
    found = []
    for match in HOME.finditer(value):
        path = match.group(1) or match.group(2)
        found += [c for c in path.split(b"/") if c]
    return found


# ---------------------------------------------------------------------------------------------
# Where the index of an object starts


class Columns:
    """The index part of each OID of a walk: after the entry of a table whose index is declared,
    or else after the column, where the walk holds the same index below two columns of one
    entry; None where neither tells."""

    def __init__(self, checklist: Checklist, oids: list[Oid]):
        self.checklist = checklist
        self.shared: dict[tuple[Oid, Oid], set[int]] = {}
        for o in oids:
            for k in range(COLUMN_START + 1, len(o)):
                self.shared.setdefault((o[: k - 1], o[k:]), set()).add(o[k - 1])

    def start(self, oid: Oid) -> int | None:
        entry = self.checklist.entry(oid)
        if entry:
            return len(entry[0]) + 1
        for k in range(COLUMN_START + 1, len(oid)):
            if len(self.shared.get((oid[: k - 1], oid[k:]), ())) > 1:
                return k
        if oid[-1] == 0:  # a scalar
            return len(oid) - 1
        return None


def _read_index(index: Oid, kinds: list[str]) -> list[tuple[str, int, bytes]] | None:
    """The parts of an index: each address, MAC address, or name with the position of its first
    octet; None where the index does not read so."""
    parts, at = [], 0
    for kind in kinds:
        if at >= len(index):
            return None
        if kind == "integer":
            at += 1
            continue
        if kind == "ipv4":
            octets, start = index[at : at + 4], at
            at += 4
            name = "address"
        elif kind == "mac":
            octets, start = index[at : at + 6], at
            at += 6
            name = "mac"
        elif kind == "inet-address":
            length = index[at + 1] if at + 1 < len(index) else -1
            octets, start = index[at + 2 : at + 2 + length], at + 2
            at += 2 + max(length, 0)
            name = "address"
            if len(octets) in (8, 20):  # zoned: the address before its zone
                octets = octets[: len(octets) - 4]
            elif len(octets) not in (0, 4, 16):
                return None
        elif kind == "inet-address-by-type":
            length = {1: 4, 2: 16}.get(index[at], -1)
            octets, start = index[at + 1 : at + 1 + length], at + 1
            at += 1 + max(length, 0)
            name = "address"
        elif kind == "string":
            length = index[at]
            octets, start = index[at + 1 : at + 1 + length], at + 1
            at += 1 + length
            name = "name"
        elif kind == "engine-id":
            length = index[at]
            octets, start = index[at + 1 : at + 1 + length], at + 1
            at += 1 + length
            name = "engine"
        elif kind == "implied":
            octets, start = index[at:], at
            at = len(index)
            name = "name"
        else:
            raise ValueError(f"an index of the kind {kind}")
        if at > len(index) or any(a > 255 for a in octets):
            return None
        if octets:
            parts.append((name, start, bytes(octets)))
    if at != len(index) and kinds[-1] != "integer":
        return None
    return parts


def _contains(arcs: Oid, data: bytes) -> bool:
    n = len(data)
    target = tuple(data)
    return any(arcs[i : i + n] == target for i in range(len(arcs) - n + 1))


def _without(arcs: Oid, replacements: set[tuple]) -> tuple:
    """The arcs with each IPv6 replacement the tool wrote blanked: an original IPv4 address that
    its octets happen to hold, as 1.0.0.0 is held by 2001:db8:0:1::4, leaks nothing. A kept
    address is not blanked, since it may hold an original, as 2001:db8::c0a8:102 does."""
    out = list(arcs)
    i = 0
    while i <= len(out) - 16:
        if tuple(out[i : i + 16]) in replacements:
            out[i : i + 16] = [-1] * 16
            i += 16
        else:
            i += 1
    return tuple(out)


# ---------------------------------------------------------------------------------------------
# Curation of a walk that is to enter the repository

HR_SW_RUN = (1, 3, 6, 1, 2, 1, 25, 4, 2, 1)
HR_SW_RUN_PERF = (1, 3, 6, 1, 2, 1, 25, 5, 1, 1)
HR_STORAGE = (1, 3, 6, 1, 2, 1, 25, 2, 3, 1)
HR_FS = (1, 3, 6, 1, 2, 1, 25, 3, 8, 1)
DSK = (1, 3, 6, 1, 4, 1, 2021, 9, 1)
HR_SW_INSTALLED = (1, 3, 6, 1, 2, 1, 25, 6, 3, 1)
SYS_DESCR = (1, 3, 6, 1, 2, 1, 1, 1, 0)


@dataclass
class Curation:
    keep_processes: set[bytes] | None = None
    drop_mounts: list[bytes] = field(default_factory=list)
    keep_installed: int | None = None
    neutral_kernel: bool = False
    replace_text: list[tuple[bytes, bytes]] = field(default_factory=list)

    def apply(self, lines: list[Line], report: "Report") -> list[Line]:
        def rows(entry: Oid, column: int, keep) -> set[Oid]:
            """The indexes of the rows whose value of the column `keep` refuses."""
            return {
                l.oid[len(entry) + 1:] for l in lines
                if under(l.oid, entry + (column,)) and not keep(l.value)
            }

        dropped: dict[Oid, set[Oid]] = {}
        if self.keep_processes is not None:
            gone = rows(HR_SW_RUN, 2, lambda v: v in self.keep_processes)
            dropped[HR_SW_RUN] = dropped[HR_SW_RUN_PERF] = gone
        if self.drop_mounts:
            def kept(v):
                return not any(isinstance(v, bytes) and v.startswith(p) for p in self.drop_mounts)

            dropped[HR_STORAGE] = rows(HR_STORAGE, 3, kept)
            dropped[HR_FS] = rows(HR_FS, 2, kept)
            dropped[DSK] = rows(DSK, 2, kept)
        if self.keep_installed is not None:
            installed = sorted({l.oid[len(HR_SW_INSTALLED) + 1:] for l in lines
                                if under(l.oid, HR_SW_INSTALLED)})
            dropped[HR_SW_INSTALLED] = set(installed[self.keep_installed:])
        out = []
        for line in lines:
            entry = next((e for e in dropped if under(line.oid, e)), None)
            if entry and line.oid[len(entry) + 1:] in dropped[entry]:
                key = f"rows of {dotted(entry)}"
                report.curated[key] = report.curated.get(key, 0) + 1
                continue
            out.append(line)
        replace = list(self.replace_text)
        if self.neutral_kernel:
            replace += self._kernel(lines)
        if replace:
            for line in out:
                if line.tag == OCTETS and isinstance(line.value, bytes):
                    new = line.value
                    for old, text in replace:
                        new = new.replace(old, text)
                    if new != line.value:
                        report.curated["text replaced"] = report.curated.get("text replaced", 0) + 1
                        line.value = new
        return out

    @staticmethod
    def _kernel(lines: list[Line]) -> list[tuple[bytes, bytes]]:
        """The release and the build of the kernel, as Linux writes them into sysDescr:
        `Linux HOST RELEASE BUILD MACHINE`."""
        descr = next((l.value for l in lines if l.oid == SYS_DESCR), None)
        if not isinstance(descr, bytes):
            return []
        words = descr.split(b" ")
        if len(words) < 5 or words[0] != b"Linux":
            return []
        release, build = words[2], b" ".join(words[3:-1])
        return [(build, b"#1 SMP"), (release, b"6.1.0")]


# ---------------------------------------------------------------------------------------------
# The anonymisation


class Leak(Exception):
    pass


@dataclass
class Report:
    dropped: dict[str, int] = field(default_factory=dict)
    curated: dict[str, int] = field(default_factory=dict)
    replaced: dict[str, int] = field(default_factory=dict)
    warnings: list[str] = field(default_factory=list)
    leaks: list[str] = field(default_factory=list)
    uncovered: dict[str, int] = field(default_factory=dict)
    unread_index: dict[str, int] = field(default_factory=dict)
    unplaced_index: dict[str, int] = field(default_factory=dict)
    files: list[str] = field(default_factory=list)
    excluded: list[str] = field(default_factory=list)

    def count(self, kind: str) -> None:
        self.replaced[kind] = self.replaced.get(kind, 0) + 1

    def text(self) -> str:
        out = ["# Report of the anonymisation", ""]
        if self.excluded:
            out += ["Left out of the capture, as large tables:"]
            out += [f"  - {e}" for e in self.excluded] + [""]
        out += ["Dropped, by the checklist:"]
        out += [f"  - {n}: {c} object(s)" for n, c in self.dropped.items() if c] or ["  - none"]
        if self.curated:
            out += ["", "Curated, by the options of the capture:"]
            out += [f"  - {n}: {c} object(s)" for n, c in sorted(self.curated.items())]
        out += ["", "Replaced (values, text, and index parts):"]
        out += [f"  - {k}: {c}" for k, c in sorted(self.replaced.items())] or ["  - none"]
        out += ["", "Text in vendor subtrees that no rule replaces; read it in the walk:"]
        out += [f"  - {o}: {c} object(s)" for o, c in sorted(self.uncovered.items())] or ["  - none"]
        if self.unread_index:
            out += ["", "Rows whose index did not read as their table's index declares:"]
            out += [f"  - {o}: {c} row(s)" for o, c in sorted(self.unread_index.items())]
        if self.unplaced_index:
            out += ["", "Objects whose index the tool could not place, so it left their OID as it"
                        " is; read them, or declare their table's index in the checklist:"]
            out += [f"  - {o}: {c} object(s)" for o, c in sorted(self.unplaced_index.items())]
        if self.warnings:
            out += ["", "Warnings:"] + [f"  - {w}" for w in self.warnings]
        out += ["", "Written:" if not self.leaks else "Nothing written; leaks:"]
        out += [f"  - {x}" for x in (self.leaks or self.files)] or ["  - nothing"]
        return "\n".join(out) + "\n"


class Anonymiser:
    """Replacements, kept in a map so that they stay the same across walks and runs. Secrets
    are kept in memory alone."""

    PREFIXES = {"name": "n", "description": "d", "serial": "s"}

    def __init__(self, checklist: Checklist, mapping: dict | None = None):
        self.checklist = checklist
        self.map = mapping or {}
        for key in ("address", "v6prefix", "v6iid", "as", "text", "mac", "engine", "counters"):
            self.map.setdefault(key, {})
        self.secret_map: dict[str, dict] = {}
        self.secrets: list[bytes] = []
        # Names known beforehand, such as the SNMP contexts the files are named by.
        self.names: list[bytes] = []
        self.report = Report()

    # -- allocation ---------------------------------------------------------------------------

    def _next(self, counter: str) -> int:
        n = self.map["counters"].get(counter, 0) + 1
        self.map["counters"][counter] = n
        return n

    def address(self, packed: bytes) -> bytes:
        if kept_address(packed):
            return packed
        known = self.map["address"].get(packed.hex())
        if known:
            return bytes.fromhex(known)
        if len(packed) == 4:
            new = self._new_v4()
        elif len(packed) == 16:
            new = self._new_v6(packed)
        else:
            raise ValueError(f"an address of {len(packed)} octets")
        self.map["address"][packed.hex()] = new.hex()
        return new

    def _new_v4(self) -> bytes:
        used = set(self.map["address"].values())
        while True:
            n = self._next("v4") - 1
            if n < 3 * 254:
                new = (V4_DOC[n // 254].network_address + 1 + n % 254).packed
            else:
                n -= 3 * 254
                if n == 0:
                    self.report.warnings.append(
                        "more than 762 IPv4 addresses: the rest went to 198.18.0.0/15 "
                        "(RFC 2544); leave out more tables"
                    )
                if n >= V4_OVERFLOW.num_addresses - 2:
                    raise Leak("more IPv4 addresses than 192.0.2.0/24, 198.51.100.0/24, "
                               "203.0.113.0/24, and 198.18.0.0/15 hold; leave out more tables")
                new = (V4_OVERFLOW.network_address + 1 + n).packed
            if new.hex() not in used:
                return new

    def _new_v6(self, packed: bytes) -> bytes:
        v6 = ipaddress.IPv6Address(packed)
        if v6.ipv4_mapped:
            return packed[:12] + self.address(v6.ipv4_mapped.packed)
        prefix, iid = packed[:8], packed[8:]
        if not v6.is_link_local:
            known = self.map["v6prefix"].get(prefix.hex())
            if not known:
                known = (V6_DOC.network_address.packed[:4]
                         + self._next("v6prefix").to_bytes(4, "big")).hex()
                self.map["v6prefix"][prefix.hex()] = known
            prefix = bytes.fromhex(known)
        if any(iid):
            known = self.map["v6iid"].get(iid.hex())
            if not known:
                known = self._next("v6iid").to_bytes(8, "big").hex()
                self.map["v6iid"][iid.hex()] = known
            iid = bytes.fromhex(known)
        return prefix + iid

    def asn(self, n: int) -> int:
        if n in (0, AS_TRANS) or 64496 <= n <= 64511 or 65536 <= n <= 65551:
            return n
        known = self.map["as"].get(str(n))
        if known is not None:
            return known
        if n < 65536:
            i = self._next("as16") - 1
            new = 64496 + i if i < 16 else 64512 + i - 16
        else:
            i = self._next("as32") - 1
            new = 65536 + i if i < 16 else 4200000000 + i - 16
        if i == 16:
            self.report.warnings.append(
                "more than 16 AS numbers of one size: the rest went to the private ranges "
                "(RFC 6996)"
            )
        self.map["as"][str(n)] = new
        return new

    def mac(self, packed: bytes) -> bytes:
        """A globally administered address keeps its vendor's prefix; a locally administered one,
        whose first octets are random, becomes one of RFC 7042's documentation addresses."""
        if kept_mac(packed) or packed[:5] == MAC_DOC:
            return packed
        known = self.map["mac"].get(packed.hex())
        if not known:
            if packed[0] & 2:
                n = self._next("mac-local") - 1
                if n > 255:
                    raise Leak("more than 256 locally administered MAC addresses")
                known = (MAC_DOC + bytes([n])).hex()
            else:
                known = (packed[:3] + self._next("mac").to_bytes(3, "big")).hex()
            self.map["mac"][packed.hex()] = known
        return bytes.fromhex(known)

    def engine(self, value: bytes) -> bytes:
        """An engine id of RFC 3411 keeps its enterprise and format, the first 5 octets (an old
        one of 12 octets its first 4), and gets a counter of the same length for the rest,
        whatever the format says the rest is: a MAC, an address, text, or octets."""
        cut = 5 if len(value) >= 5 and value[0] & 0x80 else min(4, len(value))
        prefix, data = value[:cut], value[cut:]
        if not data:
            return value
        known = self.map["engine"].get(data.hex())
        if not known:
            n = self._next("engine")
            if n >= 256 ** len(data):
                raise Leak(f"too many engine ids of {len(data)} octets of data")
            known = n.to_bytes(len(data), "big").hex()
            self.map["engine"][data.hex()] = known
        return prefix + bytes.fromhex(known)

    @staticmethod
    def engine_data(value: bytes) -> bytes:
        return value[5:] if len(value) >= 5 and value[0] & 0x80 else value[4:]

    def _texts(self) -> dict[str, dict]:
        return {**self.map["text"], **self.secret_map}

    def text(self, original: bytes, category: str) -> bytes:
        if not original:
            return original
        known = self._texts().get(original.hex())
        if known and category == "secret" and known["category"] != "secret":
            # A --secret that the map knows from a column, such as a description, is replaced
            # wherever it stands from now on, by the replacement it already has.
            self.secret_map[original.hex()] = {"category": category, "new": known["new"]}
            return bytes.fromhex(known["new"])
        if known:
            return bytes.fromhex(known["new"])
        if category == "secret":
            new = b"x" * len(original)
            self.secret_map[original.hex()] = {"category": category, "new": new.hex()}
            return new
        prefix = self.PREFIXES[category]
        n = self._next(category)
        word = f"{prefix}{n}"
        if len(word) <= len(original):
            new = (word + "x" * (len(original) - len(word))).encode()
        else:
            # Too short for a prefix and a number: letters, the counter in base 26.
            letters, k = "", n
            for _ in original:
                letters, k = chr(ord("a") + k % 26) + letters, k // 26
            if k:
                raise Leak(f"too many {category} values of {len(original)} octets")
            new = letters.encode()
        self.map["text"][original.hex()] = {"category": category, "new": new.hex()}
        return new

    # -- one device ---------------------------------------------------------------------------

    def run(self, walks: dict[str, list[Line]]) -> dict[str, list[Line]]:
        """Anonymises the walks of one device, by file name; raises Leak if an original remains."""
        checklist = self.checklist
        kept: dict[str, list[Line]] = {}
        for _, name in checklist.drop:
            self.report.dropped.setdefault(name, 0)
        for file, lines in walks.items():
            kept[file] = []
            for line in lines:
                dropped = checklist.dropped_by(line.oid)
                if dropped is None:
                    kept[file].append(line)
                else:
                    self.report.dropped[checklist.drop[dropped][1]] += 1
        self.columns = {f: Columns(checklist, [l.oid for l in lines]) for f, lines in kept.items()}
        originals = self._collect(kept)
        out = {}
        for file, lines in kept.items():
            self._file = file
            out[file] = [self._line(line) for line in lines]
        self._structure(kept, out)
        self._uncovered(kept)
        self.report.leaks = self._leaks(originals, out)
        if self.report.leaks:
            raise Leak("\n".join(self.report.leaks))
        return out

    def _start(self, oid: Oid, file: str | None = None) -> int | None:
        return self.columns[file or self._file].start(oid)

    def _collect(self, walks: dict[str, list[Line]]) -> dict[str, set]:
        """Every original the walks hold, which the replacement and the search for leaks use."""
        found: dict[str, set] = {
            "address": set(), "text": set(), "description": set(), "as": set(), "mac": set(),
            "engine": set(),
        }

        def name(value: bytes, category: str = "name") -> None:
            if value:
                self.text(value, category)
                found["description" if category == "description" else "text"].add(value)

        def address(value: bytes) -> None:
            if len(value) in (4, 16):
                found["address"].add(value)

        def text(value: bytes) -> None:
            for c in home_components(value):
                name(c)
            if printable(value):
                for _, packed in text_addresses(value.decode()):
                    address(packed)
                for _, packed in text_macs(value.decode()):
                    found["mac"].add(packed)

        for secret in self.secrets:
            name(secret, "secret")
        for context in self.names:
            name(context)
        for file, lines in walks.items():
            self._file = file
            for line in lines:
                category = self.checklist.category(line.oid)
                value = line.value
                if line.tag == IPADDRESS or category == "address":
                    if isinstance(value, bytes):
                        address(value[:16] if len(value) >= 16 else value[:4])
                elif category == "as" and line.tag in NUMBERS:
                    found["as"].add(value)
                elif isinstance(value, bytes) and category in ("mac", "lldp-id", "engine-id"):
                    for kind, part in self._embedded(value, category):
                        if kind == "mac":
                            found["mac"].add(part)
                        elif kind == "address":
                            address(part)
                        elif kind == "engine":
                            found["engine"].add(self.engine_data(part))
                        else:
                            name(part)
                elif category in self.PREFIXES and isinstance(value, bytes):
                    name(value, category)
                    if category == "name" and b"." in value:
                        # The host of a fully qualified name stands alone in other text too.
                        host = value.split(b".")[0]
                        if len(host) >= INSIDE:
                            name(host)
                if line.tag == OCTETS and value:
                    text(value)
                oids = [line.oid] + ([value] if line.tag == OID else [])
                for o in oids:
                    for kind, part in self._index_parts(o):
                        if kind == "address":
                            address(part)
                        elif kind == "mac":
                            found["mac"].add(part)
                        elif kind == "name":
                            name(part)
                        elif kind == "engine":
                            found["engine"].add(self.engine_data(part))
                        elif kind == "text":
                            text(part)
        found["address"] = {a for a in found["address"] if self.address(a) != a}
        found["as"] = {n for n in found["as"] if self.asn(n) != n}
        found["mac"] = {m for m in found["mac"] if self.mac(m) != m}
        found["engine"] = {d for d in found["engine"] if d}
        return found

    @staticmethod
    def _embedded(value: bytes, category: str) -> list[tuple[str, bytes]]:
        """What a value of a column of MAC addresses, LLDP ids, or engine ids holds."""
        if category == "mac":
            return [("mac", value)] if len(value) == 6 else []
        if category == "lldp-id":
            if len(value) == 6 and not printable(value):
                return [("mac", value)]
            if len(value) in (5, 17) and value[0] in (1, 2):  # a network address
                return [("address", value[1:])]
            return [("name", value)] if printable(value) else []
        # An engine id: its data is replaced whole, whatever its format (see `engine`).
        return [("engine", value)]

    def _index_parts(self, oid: Oid) -> list[tuple[str, bytes]]:
        """The addresses, MAC addresses, and names an index holds by its declaration, and the
        text of each string an undeclared index holds."""
        entry = self.checklist.entry(oid)
        if entry:
            root, kinds = entry
            parts = _read_index(oid[len(root) + 1:], kinds)
            if parts is not None:
                return [(kind, data) for kind, _, data in parts]
            key = dotted(root)
            self.report.unread_index[key] = self.report.unread_index.get(key, 0) + 1
            return []
        start = self._start(oid)
        if start is None:
            return []
        return [("text", data) for _, data in _strings(oid, start)]

    def _line(self, line: Line) -> Line:
        oid = self._oid(line.oid)
        category = self.checklist.category(line.oid)
        value = line.value
        if line.tag == IPADDRESS or (category == "address" and isinstance(value, bytes)):
            if len(value) in (4, 16):
                new = self.address(value)
            elif len(value) in (8, 20):  # a zoned address keeps its zone
                cut = 4 if len(value) == 8 else 16
                new = self.address(value[:cut]) + value[cut:]
            else:
                new = value
            if new != value:
                self.report.count("address")
            return Line(oid, line.tag, new)
        if category == "as" and line.tag in NUMBERS:
            new = self.asn(value)
            if new != value:
                self.report.count("as")
            return Line(oid, line.tag, new)
        if isinstance(value, bytes) and category in ("mac", "lldp-id", "engine-id"):
            new = value
            for kind, part in self._embedded(value, category):
                replacement = {"mac": self.mac, "address": self.address, "engine": self.engine}.get(
                    kind, lambda p: self.text(p, "name"))(part)
                new = new.replace(part, replacement)
                if replacement != part:
                    self.report.count(f"{kind} in {category}")
            return Line(oid, line.tag, new)
        if category in self.PREFIXES and isinstance(value, bytes) and value:
            self.report.count(category)
            return Line(oid, line.tag, self.text(value, category))
        if line.tag == OCTETS and value:
            return Line(oid, line.tag, self._octets(value))
        if line.tag == OID:  # a RowPointer names a row of a table by its index
            return Line(oid, line.tag, self._oid(value, value=True))
        return Line(oid, line.tag, value)

    def _inside(self, value: bytes) -> bytes:
        """Text of the same length: home paths, and names, serial numbers, and secrets inside."""
        def home(match: re.Match) -> bytes:
            path = match.group(0)
            parts = path.split(b"/")  # b"", b"home" or b"root", then the components
            return b"/".join(parts[:2] + [self.text(p, "name") for p in parts[2:]])

        new = HOME.sub(home, value)
        if new != value:
            self.report.count("home path")
        for original, entry in sorted(self._texts().items(), key=lambda e: -len(e[0])):
            original = bytes.fromhex(original)
            if entry["category"] == "secret" or (
                len(original) >= INSIDE and entry["category"] in INSIDE_CATEGORIES
            ):
                if original in new:
                    new = new.replace(original, bytes.fromhex(entry["new"]))
                    self.report.count(entry["category"] + " inside text")
        return new

    def _macs_in_text(self, text: str) -> str:
        """Text with each MAC address replaced, spelled with separators or, where the map knows
        it, as twelve hex digits without them in either case; of the same length."""
        for (start, end), packed in reversed(text_macs(text)):
            replacement = self.mac(packed)
            if replacement != packed:
                sep = ":" if ":" in text[start:end] else "-" if "-" in text[start:end] else None
                spelled = (sep.join(f"{b:02x}" for b in replacement) if sep else
                           ".".join(replacement.hex()[i:i + 4] for i in (0, 4, 8)))
                text = text[:start] + spelled + text[end:]
                self.report.count("mac inside text")
        known = {o: r for o, r in self.map["mac"].items() if o != r}
        if not known:
            return text

        def bare(match: re.Match) -> str:
            # One pass, so that a replacement that is another MAC's original stays as written.
            self.report.count("mac as hex in text")
            new = known[match.group(0).lower()]
            return new.upper() if match.group(0).isupper() else new

        pattern = "|".join(sorted(known, key=len, reverse=True))
        return re.sub(pattern, bare, text, flags=re.IGNORECASE)

    def _octets(self, value: bytes) -> bytes:
        known = self._texts().get(value.hex())
        if known and known["category"] != "description":
            self.report.count(known["category"])
            return bytes.fromhex(known["new"])
        if len(value) in (4, 16) and self.map["address"].get(value.hex()):
            self.report.count("address")
            return bytes.fromhex(self.map["address"][value.hex()])
        new = self._inside(value)
        if not printable(new):
            for original, replacement in self.map["mac"].items():
                original = bytes.fromhex(original)
                if original in new:
                    new = new.replace(original, bytes.fromhex(replacement))
                    self.report.count("mac")
            return new
        text = new.decode()
        for (start, end), packed in reversed(text_addresses(text)):
            replacement = self.address(packed)
            if replacement != packed:
                text = text[:start] + str(ipaddress.ip_address(replacement)) + text[end:]
                self.report.count("address inside text")
        text = self._macs_in_text(text)

        def asn(match: re.Match) -> str:
            known = self.map["as"].get(match.group(2))
            if known is None:
                return match.group(0)
            self.report.count("as inside text")
            return f"{match.group(1)}{known}"

        return AS_TEXT.sub(asn, text).encode()

    def _oid(self, oid: Oid, value: bool = False) -> Oid:
        """The OID with its index part rewritten; the entry and the column stay. An OID as a
        value that names no object of the walk, such as a sysObjectID, stays as it is."""
        entry = self.checklist.entry(oid)
        if entry:
            root, kinds = entry
            start = len(root) + 1
            parts = _read_index(oid[start:], kinds)
            if parts is not None:
                arcs = list(oid)
                for kind, at, data in parts:
                    new = {"address": self.address, "mac": self.mac, "engine": self.engine}.get(
                        kind, lambda d: self.text(d, "name"))(data)
                    if new != data:
                        arcs[start + at : start + at + len(data)] = list(new)
                        self.report.count(f"{kind} in an index")
                return tuple(arcs)
        start = self._start(oid)
        if start is None:
            if not value:
                key = dotted(oid[:COLUMN_START + 1])
                self.report.unplaced_index[key] = self.report.unplaced_index.get(key, 0) + 1
            return oid
        return self._fallback(oid, start)

    def _fallback(self, oid: Oid, start: int) -> Oid:
        """An index no rule declares: text with its length before it, and known IPv6, MAC, and
        IPv4 addresses as runs of sub-identifiers, from the index's start on."""
        arcs = list(oid)
        i = start
        while i < len(arcs):
            length = arcs[i]
            run = arcs[i + 1 : i + 1 + length]
            if 0 < length == len(run) and all(a < 256 for a in run) and printable(bytes(run)):
                new = self._macs_in_text(self._inside(bytes(run)).decode()).encode()
                known = self._texts().get(bytes(run).hex())
                if known and known["category"] != "description":
                    new = bytes.fromhex(known["new"])
                if new != bytes(run):
                    arcs[i + 1 : i + 1 + length] = list(new)
                    self.report.count("text in an index")
                i += 1 + length
                continue
            for n, table in ((16, "address"), (6, "mac"), (4, "address")):
                run = arcs[i : i + n]
                known = self.map[table].get(bytes(run).hex()) if (
                    len(run) == n and all(a < 256 for a in run)) else None
                if known:
                    arcs[i : i + n] = list(bytes.fromhex(known))
                    self.report.count(f"{table} in an index")
                    i += n
                    break
            else:
                i += 1
        return tuple(arcs)

    def _structure(self, before: dict[str, list[Line]], after: dict[str, list[Line]]) -> None:
        """Each object keeps its type, the length of its OID, and every arc before its index."""
        for file in before:
            for old, new in zip(before[file], after[file]):
                start = self._start(old.oid, file)
                start = len(old.oid) if start is None else start
                if (len(old.oid) != len(new.oid) or old.tag != new.tag
                        or old.oid[:start] != new.oid[:start]):
                    raise AssertionError(f"{file}: {dotted(old.oid)} changed its shape")
            if len({l.oid for l in after[file]}) != len(after[file]):
                raise AssertionError(f"{file}: two objects got the same OID")

    def _uncovered(self, walks: dict[str, list[Line]]) -> None:
        for lines in walks.values():
            for line in lines:
                oid = line.oid
                if not under(oid, (1, 3, 6, 1, 4, 1)) or len(oid) < 7:
                    continue
                if line.tag != OCTETS or not line.value or self.checklist.category(oid):
                    continue
                key = dotted(oid[:7])
                self.report.uncovered[key] = self.report.uncovered.get(key, 0) + 1

    def _leaks(self, originals: dict[str, set], out: dict[str, list[Line]]) -> list[str]:
        """Where an original still stands, by file, OID, and kind; never the original itself.
        In an OID it looks at the index part alone."""
        leaks = []
        texts = originals["text"]
        inside = {
            t for t in texts
            if len(t) >= INSIDE and self._texts()[t.hex()]["category"] in INSIDE_CATEGORIES
        }
        addresses, macs = originals["address"], originals["mac"]
        engines = {e for e in originals["engine"] if len(e) >= INSIDE}
        replaced_v6 = {tuple(bytes.fromhex(v)) for v in self.map["address"].values() if len(v) == 32}
        for file, lines in out.items():
            for line in lines:
                where = f"{file}: {dotted(line.oid)}"
                value = line.value
                for arcs in [line.oid] + ([value] if line.tag == OID else []):
                    start = self.columns[file].start(arcs)
                    # Where the index part is unknown: everything after the shortest column. An
                    # IPv4 original the column's own arcs happen to spell is refused too; the
                    # report then names the table, whose index the checklist declares.
                    index = arcs[COLUMN_START + 1:] if start is None else arcs[start:]
                    if any(_contains(_without(index, replaced_v6), a) for a in addresses):
                        leaks.append(f"{where}: an address in an OID")
                    for _, string in _strings(index, 0):
                        if self._text_leaks(string.decode(), addresses, macs):
                            leaks.append(f"{where}: an address or a MAC address in a string of an OID")
                    if any(_contains(index, m) for m in macs):
                        leaks.append(f"{where}: a MAC address in an OID")
                    if any(_contains(index, t) for t in inside):
                        leaks.append(f"{where}: a name, serial, or secret in an OID")
                    if any(_contains(index, e) for e in engines):
                        leaks.append(f"{where}: an engine id in an OID")
                category = self.checklist.category(line.oid)
                if category == "as" and value in originals["as"]:
                    leaks.append(f"{where}: an AS number")
                if not isinstance(value, bytes):
                    continue
                cut = {8: 4, 20: 16}.get(len(value), len(value)) if category == "address" else len(value)
                if len(value) in (4, 8, 16, 20) and value[:cut] in addresses:
                    leaks.append(f"{where}: an address")
                if any(m in value for m in macs):
                    leaks.append(f"{where}: a MAC address")
                if any(e in value for e in engines) or (
                        category == "engine-id" and self.engine_data(value) in originals["engine"]):
                    leaks.append(f"{where}: an engine id")
                if category == "description" and value in originals["description"]:
                    leaks.append(f"{where}: a description")
                if value in texts or any(t in value for t in inside):
                    leaks.append(f"{where}: a name, serial, or secret")
                if printable(value):
                    text = value.decode()
                    leaks += [f"{where}: {kind}" for kind in self._text_leaks(text, addresses, macs)]
                    for n in originals["as"]:
                        if any(m.group(2) == str(n) for m in AS_TEXT.finditer(text)):
                            leaks.append(f"{where}: an AS number in text")
        return leaks

    @staticmethod
    def _text_leaks(text: str, addresses: set, macs: set) -> list[str]:
        kinds = []
        if any(packed in addresses for _, packed in text_addresses(text)):
            kinds.append("an address in text")
        if any(packed in macs for _, packed in text_macs(text)):
            kinds.append("a MAC address in text")
        if any(m.hex() in text.lower() for m in macs):
            kinds.append("a MAC address as hex in text")
        return kinds


def _strings(oid: Oid, start: int) -> list[tuple[int, bytes]]:
    """The printable strings with their length before them in an index."""
    found, i = [], start
    while i < len(oid):
        length = oid[i]
        run = oid[i + 1 : i + 1 + length]
        if 0 < length == len(run) and all(a < 256 for a in run) and printable(bytes(run)):
            found.append((i + 1, bytes(run)))
            i += 1 + length
        else:
            i += 1
    return found


# ---------------------------------------------------------------------------------------------
# Files


def private_dir(path: Path) -> Path:
    path.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(path, 0o700)
    return path


def write_private(path: Path, text: str) -> None:
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    os.fchmod(fd, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(text)


SAFE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*")


def context_of(file: str) -> tuple[str, bytes | None]:
    """The device and the context of a file NAME.snmprec, NAME@CONTEXT.snmprec, or
    NAME@x<hex>.snmprec."""
    stem = file.removesuffix(".snmprec")
    device, at, context = stem.partition("@")
    if not at:
        return device, None
    if re.fullmatch(r"x(?:[0-9a-f]{2})+", context):
        return device, bytes.fromhex(context[1:])
    if "/" in context or "\0" in context or ".." in context or not context:
        raise SystemExit(f"walks: the context of {file!r} cannot name a file")
    return device, context.encode()


def file_of(device: str, context: bytes | None) -> str:
    if context is None:
        return f"{device}.snmprec"
    text = context.decode(errors="replace")
    if SAFE.fullmatch(text) and ".." not in text and not re.fullmatch(r"x[0-9a-f]+", text):
        return f"{device}@{text}.snmprec"
    return f"{device}@x{context.hex()}.snmprec"


# ---------------------------------------------------------------------------------------------
# Credentials and capture

# The directives of snmp.conf that hold a credential.
SECRET_DIRECTIVES = {
    "defcommunity", "defsecurityname", "defpassphrase", "defauthpassphrase", "defprivpassphrase",
    "defauthmasterkey", "defprivmasterkey", "defauthlocalizedkey", "defprivlocalizedkey",
}
# The options of net-snmp that would put a credential on a command line.
REFUSED_OPTIONS = ("-c", "-u", "-A", "-X", "-3m", "-3M", "-3k", "-3K", "-Y")
ENVIRONMENT = {
    "WALKS_COMMUNITY": "defCommunity", "WALKS_USER": "defSecurityName",
    "WALKS_LEVEL": "defSecurityLevel", "WALKS_AUTH_TYPE": "defAuthType",
    "WALKS_AUTH": "defAuthPassphrase", "WALKS_PRIV_TYPE": "defPrivType",
    "WALKS_PRIV": "defPrivPassphrase",
}


def credentials(path: str | None, environ: dict[str, str]) -> list[tuple[str, str]]:
    """The directives of snmp.conf that hold the credentials, from the file or the environment."""
    if path:
        mode = os.stat(path).st_mode
        if mode & (stat.S_IRWXG | stat.S_IRWXO):
            raise SystemExit(f"walks: {path} is readable by others; chmod 600 it")
        directives = []
        for line in Path(path).read_text().splitlines():
            key, _, value = line.strip().partition(" ")
            if key and not key.startswith("#"):
                directives.append((key, value.strip()))
        return directives
    directives = [(d, environ[e]) for e, d in ENVIRONMENT.items() if environ.get(e)]
    if "WALKS_COMMUNITY" in environ:
        directives.append(("defVersion", "2c"))
    elif "WALKS_USER" in environ:
        directives.append(("defVersion", "3"))
    if not directives:
        raise SystemExit("walks: give the credentials with --credentials FILE or WALKS_*")
    return directives


def secrets_of(directives: list[tuple[str, str]]) -> list[bytes]:
    return [v.encode() for k, v in directives if k.lower() in SECRET_DIRECTIVES and v]


def refuse_credentials(options: list[str]) -> None:
    for option in options:
        if option.startswith(REFUSED_OPTIONS):
            raise SystemExit(f"walks: {option[:3]} puts a credential on the command line; "
                             "give it with --credentials or WALKS_*")


class Agent:
    """The agent of one device, asked with the net-snmp commands, whose credentials stand in a
    temporary snmp.conf of mode 0600."""

    def __init__(self, options: list[str], directives: list[tuple[str, str]],
                 repetitions: int | None, version: str):
        self.options = list(options)
        self.repetitions = repetitions
        self.version = version
        self.dir = tempfile.mkdtemp(prefix="walks-")
        write_private(Path(self.dir) / "snmp.conf",
                      "".join(f"{k} {v}\n" for k, v in directives))
        self.env = {**os.environ, "SNMPCONFPATH": self.dir, "SNMP_PERSISTENT_DIR": self.dir}

    def close(self) -> None:
        shutil.rmtree(self.dir, ignore_errors=True)

    def _run(self, command: str, extra: list[str], root: Oid) -> str:
        # The agent stands last among the options; net-snmp reads the OID after it.
        args = [command, "-m", "", "-On", "-Oe", "-Ot", "-Ox", *extra, *self.options, dotted(root)]
        done = subprocess.run(args, capture_output=True, text=True, errors="replace", env=self.env)
        if done.returncode != 0 and not done.stdout:
            raise SystemExit(f"walks: {command} failed: {done.stderr.strip()}")
        return done.stdout

    def bulkwalk(self, root: Oid) -> list[Line]:
        if self.version == "1":
            lines = read_netsnmp(self._run("snmpwalk", [], root))
        else:
            extra = [f"-Cr{self.repetitions}"] if self.repetitions else []
            lines = read_netsnmp(self._run("snmpbulkwalk", extra, root))
        return [l for l in lines if under(l.oid, root)]

    def next(self, oid: Oid) -> Oid | None:
        lines = read_netsnmp(self._run("snmpgetnext", [], oid))
        return lines[0].oid if lines else None


def walk(agent, root: Oid, excluded: list[Oid]) -> list[Line]:
    """Walks the subtree, around the excluded ones: where one lies below the root, it steps
    through the root's children with getNext and walks each child that holds none whole."""
    if any(under(root, e) for e in excluded):
        return []
    if not any(under(e, root) for e in excluded):
        return agent.bulkwalk(root)
    lines: list[Line] = []
    current: Oid = root
    while True:
        found = agent.next(current)
        if found is None or not under(found, root) or len(found) <= len(root):
            return lines
        child = found[: len(root) + 1]
        lines += walk(agent, child, excluded)
        current = child[:-1] + (child[-1] + 1,)


def curation_of(args: argparse.Namespace) -> Curation:
    def listed(text: str | None) -> list[bytes]:
        return [p.encode() for p in (text or "").split(",") if p]

    pairs = []
    for item in args.replace_text:
        old, sep, new = item.partition("=")
        if not sep or not old:
            raise SystemExit(f"walks: --replace-text takes OLD=NEW, not {item!r}")
        pairs.append((old.encode(), new.encode()))
    return Curation(
        keep_processes=set(listed(args.keep_processes)) if args.keep_processes else None,
        drop_mounts=listed(args.drop_mounts),
        keep_installed=args.keep_installed,
        neutral_kernel=args.neutral_kernel,
        replace_text=pairs,
    )


def capture(args: argparse.Namespace) -> int:
    checklist = load_checklist()
    profile = tomllib.loads((ROOT / "profiles" / f"{args.profile}.toml").read_text())
    quirks = profile.get("quirks", {})
    scenarios = profile.get("scenarios", []) + [v for vs in profile.get("variants", []) for v in vs]
    options = args.options
    if options and options[0] == "--":
        options = options[1:]
    if not options:
        raise SystemExit("walks: name the agent, after -- and any net-snmp options")
    refuse_credentials(options)
    directives = credentials(args.credentials, dict(os.environ))
    if quirks.get("timeout"):
        options = ["-t", str(quirks["timeout"]), *options]
    version = next((v for k, v in directives if k.lower() == "defversion"), "2c")
    for i, o in enumerate(options[:-1]):
        if o == "-v":
            version = options[i + 1]
    excluded = [o for o, _ in checklist.large] + [parse_oid(o) for o in args.exclude]
    roots = [parse_oid(r) for r in args.root] or [(1,)]
    raw = private_dir(Path(args.raw))
    repetitions = quirks.get("max_repetitions", args.repetitions)

    def walk_all(extra: list[str], conf: list[tuple[str, str]]) -> list[Line]:
        agent = Agent([*extra, *options], conf, repetitions, version)
        try:
            return [line for root in roots for line in walk(agent, root, excluded)]
        finally:
            agent.close()

    walks: dict[str, list[Line]] = {}
    default = walk_all([], directives)
    if not default:
        raise SystemExit("walks: the agent answered nothing")
    walks[file_of(args.name, None)] = default
    contexts = sorted(set(context_names(checklist, scenarios, default))
                      | {c.encode() for c in args.context})
    community = next((v for k, v in directives if k.lower() == "defcommunity"), None)
    for context in contexts:
        if version == "3":
            conf, extra = directives, ["-n", context.decode(errors="replace")]
        else:
            rule = quirks.get("context")
            if not rule or community is None:
                print(f"walks: a context needs SNMPv3, or a community rule in the profile; "
                      f"{file_of(args.name, context)} is left out", file=sys.stderr)
                continue
            named = rule.replace("{community}", community).replace(
                "{context}", context.decode(errors="replace"))
            conf = [(k, v) for k, v in directives if k.lower() != "defcommunity"]
            conf, extra = conf + [("defCommunity", named)], []
            args.secret.append(named)
        walks[f"{args.name}@x{context.hex()}.snmprec"] = walk_all(extra, conf)
    for file, lines in walks.items():
        write_private(raw / file, write_snmprec(lines))
    secrets = secrets_of(directives) + [s.encode() for s in args.secret]
    excluded_names = [f"{dotted(o)} {n}" for o, n in checklist.large]
    excluded_names += [dotted(parse_oid(o)) for o in args.exclude]
    return anonymise_files(walks, secrets, args, checklist, excluded_names)


def anonymise_files(
    walks: dict[str, list[Line]],
    secrets: list[bytes],
    args: argparse.Namespace,
    checklist: Checklist,
    excluded: list[str] | None = None,
) -> int:
    map_path = Path(args.map)
    mapping = json.loads(map_path.read_text()) if map_path.exists() else None
    anonymiser = Anonymiser(checklist, mapping)
    anonymiser.secrets = secrets
    anonymiser.report.excluded = excluded or []
    curation = curation_of(args)
    named: dict[str, tuple[str, bytes | None]] = {}
    for file in list(walks):
        named[file] = context_of(file)
        walks[file] = curation.apply(walks[file], anonymiser.report)
    anonymiser.names = [c for _, c in named.values() if c]
    try:
        result = anonymiser.run(walks)
    except Leak as error:
        if not anonymiser.report.leaks:
            anonymiser.report.leaks = [str(error)]
        print(anonymiser.report.text())
        return 1
    out = private_dir(Path(args.out))
    for file, lines in result.items():
        device, context = named[file]
        if context is not None:
            context = anonymiser.text(context, "name")
        target = out / file_of(device, context)
        write_private(target, write_snmprec(lines))
        anonymiser.report.files.append(str(target))
    private_dir(map_path.parent)
    write_private(map_path, json.dumps(anonymiser.map, indent=1, sort_keys=True))
    report = anonymiser.report.text()
    if args.report:
        write_private(Path(args.report), report)
    print(report)
    return 0


def anonymise(args: argparse.Namespace) -> int:
    checklist = load_checklist()
    walks = {Path(f).name: read_snmprec(Path(f).read_text()) for f in args.walks}
    return anonymise_files(walks, [s.encode() for s in args.secret], args, checklist)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="walks.py",
        description=__doc__.split("\n\n")[0],
        epilog=(
            "Example: tools/walks/walks.py capture --profile linux-net-snmp --name core-01 "
            "--credentials ~/core-01.conf -- 192.0.2.10, where ~/core-01.conf, of mode 0600, "
            "holds 'defVersion 2c' and 'defCommunity ...'. Then read the report and the files "
            "under --out, and copy a walk into the repository only when the report names no "
            "leak and nothing in the walk is left to replace. Run 'pydoc3 tools/walks/walks.py' "
            "for the details."
        ),
    )
    commands = parser.add_subparsers(dest="command", required=True)
    scratch = ROOT / ".scratch" / "walks"

    def common(p: argparse.ArgumentParser) -> None:
        p.add_argument("--out", default=str(scratch / "out"),
                       help="where the anonymised walks go (default: %(default)s)")
        p.add_argument("--map", default=str(scratch / "map.json"),
                       help="the map of originals to replacements, local only (default: %(default)s)")
        p.add_argument("--report", help="also write the report to this file")
        p.add_argument("--secret", action="append", default=[],
                       help="a further text to replace wherever it stands")
        p.add_argument("--keep-processes", metavar="NAME,...",
                       help="keep only the processes of these names in hrSWRunTable")
        p.add_argument("--drop-mounts", metavar="PREFIX,...",
                       help="drop the storage, file system, and disk rows of these paths")
        p.add_argument("--keep-installed", type=int, metavar="N",
                       help="keep the first N rows of hrSWInstalledTable")
        p.add_argument("--neutral-kernel", action="store_true",
                       help="write the kernel release and build of sysDescr as 6.1.0 and #1 SMP")
        p.add_argument("--replace-text", action="append", default=[], metavar="OLD=NEW",
                       help="replace this text wherever it stands in a value (repeatable)")

    c = commands.add_parser("capture", help="walk an agent and anonymise its walks")
    c.add_argument("--profile", required=True, help="the device profile, a file of profiles/")
    c.add_argument("--name", required=True, help="the walk's name: lower-case letters, digits, -")
    c.add_argument("--credentials", metavar="FILE",
                   help="snmp.conf directives of the credentials, mode 0600 (else WALKS_*)")
    c.add_argument("--raw", default=str(scratch / "raw"),
                   help="where the raw walks go; they hold secrets (default: %(default)s)")
    c.add_argument("--root", action="append", default=[],
                   help="walk only below this OID (repeatable; default: everything)")
    c.add_argument("--exclude", action="append", default=[],
                   help="leave out this subtree as well (repeatable)")
    c.add_argument("--context", action="append", default=[],
                   help="walk this SNMP context as well (repeatable)")
    c.add_argument("--repetitions", type=int, default=None,
                   help="rows of a getBulk request, where the profile names none")
    common(c)
    c.add_argument("options", nargs=argparse.REMAINDER,
                   help="-- then net-snmp options without credentials, and the agent")

    a = commands.add_parser("anonymise", help="anonymise walks already captured")
    common(a)
    a.add_argument("walks", nargs="+",
                   help="snmprec files of one device: NAME.snmprec and NAME@CONTEXT.snmprec")
    args = parser.parse_args(argv)
    if args.command == "capture":
        if not re.fullmatch(r"[a-z0-9][a-z0-9-]*", args.name):
            parser.error("--name takes lower-case letters, digits, and -")
        return capture(args)
    return anonymise(args)


if __name__ == "__main__":
    sys.exit(main())
