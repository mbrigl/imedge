"""Unit tests of walks.py: the anonymisation, its checklist, the reading of net-snmp's output, and
the walk around large tables. scripts/test-walks.sh runs them."""

import argparse
import contextlib
import io
import ipaddress
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import walks  # noqa: E402
from walks import Line, parse_oid  # noqa: E402

CHECKLIST = walks.load_checklist()


def octets(oid, text):
    return Line(parse_oid(oid), walks.OCTETS, text.encode() if isinstance(text, str) else text)


def number(oid, n, tag=walks.INTEGER):
    return Line(parse_oid(oid), tag, n)


def ip(oid, address):
    return Line(parse_oid(oid), walks.IPADDRESS, ipaddress.IPv4Address(address).packed)


def arcs(text):
    return ".".join(str(b) for b in text.encode())


PEER = "10.77.88.99"
PEER_V6 = "2a01:4f8:1:2::99"
VRF = "CUSTOMER-ACME"
HOST = "core-router-01"
SERIAL = "FOC1234X5YZ"
COMMUNITY = "s3cret-comm"
MAC = bytes.fromhex("0050569a1b2c")

# The originals, as text, octets, and OID arcs.
ORIGINAL_TEXT = [PEER, PEER_V6, VRF, HOST, SERIAL, COMMUNITY, "Jane Doe", "uplink to ACME"]


def device():
    """A walk with an original in each place: values, text, and indexes of each kind."""
    peer = PEER
    v6 = ipaddress.IPv6Address(PEER_V6).packed
    v6_arcs = ".".join(map(str, v6))
    return [
        octets("1.3.6.1.2.1.1.1.0", f"Linux {HOST} 6.1.0 #1 SMP x86_64"),
        Line(parse_oid("1.3.6.1.2.1.1.2.0"), walks.OID, parse_oid("1.3.6.1.4.1.8072.3.2.10")),
        octets("1.3.6.1.2.1.1.4.0", "Jane Doe"),
        octets("1.3.6.1.2.1.1.5.0", f"{HOST}.example.net"),
        octets("1.3.6.1.2.1.1.6.0", "Rack 7, Vienna"),
        octets("1.3.6.1.2.1.2.2.1.2.1", "eth0"),
        octets("1.3.6.1.2.1.2.2.1.6.1", MAC),
        octets("1.3.6.1.2.1.31.1.1.1.18.1", "uplink to ACME"),
        octets("1.3.6.1.2.1.47.1.1.1.1.11.1", SERIAL),
        octets("1.3.6.1.2.1.25.4.2.1.2.1", f"snmptrapd {COMMUNITY}"),
        # BGP4-MIB: the address as the index and as values; AS numbers.
        number("1.3.6.1.2.1.15.2.0", 65010),
        ip(f"1.3.6.1.2.1.15.3.1.1.{peer}", "10.0.0.1"),
        number(f"1.3.6.1.2.1.15.3.1.2.{peer}", 6),
        ip(f"1.3.6.1.2.1.15.3.1.7.{peer}", peer),
        number(f"1.3.6.1.2.1.15.3.1.9.{peer}", 4200000001),
        # FRR's bgp4V2PeerTable: instance, type, and the address with no length.
        number(f"1.3.6.1.3.5.1.1.2.1.13.1.1.{peer}", 6),
        octets(f"1.3.6.1.3.5.1.1.2.1.5.1.1.{peer}", ipaddress.IPv4Address(peer).packed),
        number(f"1.3.6.1.3.5.1.1.2.1.10.1.2.{v6_arcs}", 65011, walks.GAUGE32),
        number(f"1.3.6.1.3.5.1.1.2.1.13.1.2.{v6_arcs}", 6),
        # IP-MIB's ipAddressTable: the address only in the index, and a RowPointer to a prefix.
        number(f"1.3.6.1.2.1.4.34.1.3.1.4.{peer}", 1),
        Line(parse_oid(f"1.3.6.1.2.1.4.34.1.5.1.4.{peer}"), walks.OID,
             parse_oid(f"1.3.6.1.2.1.4.32.1.5.1.1.4.{peer}.24")),
        number(f"1.3.6.1.2.1.4.32.1.5.1.1.4.{peer}.24", 1),
        number(f"1.3.6.1.2.1.4.34.1.3.2.16.{v6_arcs}", 1),
        # A VRF named in a string index and in a value, and text that names the peer.
        octets(f"1.3.6.1.4.1.9.9.468.1.1.1.2.{len(VRF)}.{arcs(VRF)}", VRF),
        number(f"1.3.6.1.2.1.10.166.11.1.2.2.1.6.{len(VRF)}.{arcs(VRF)}", 1),
        octets(f"1.3.6.1.2.1.10.166.11.1.2.2.1.3.{len(VRF)}.{arcs(VRF)}", "a VRF's description"),
        octets("1.3.6.1.2.1.25.4.2.1.4.2", f"/usr/bin/peer --to {peer} --as AS65010"),
    ]


def serialised(walk):
    return walks.write_snmprec(walk)


class Anonymisation(unittest.TestCase):
    def run_device(self, walk=None, mapping=None):
        anonymiser = walks.Anonymiser(CHECKLIST, mapping)
        anonymiser.secrets = [COMMUNITY.encode()]
        out = anonymiser.run({"router.snmprec": walk or device()})
        return anonymiser, out["router.snmprec"]

    def test_no_original_remains_in_a_value_text_or_index(self):
        _, out = self.run_device()
        text = serialised(out)
        for original in ORIGINAL_TEXT + ["65010", "4200000001", "65011"]:
            self.assertNotIn(original, text)
        packed = [ipaddress.ip_address(a).packed for a in (PEER, PEER_V6)]
        for line in out:
            for data in [*packed, MAC, VRF.encode(), SERIAL.encode()]:
                self.assertFalse(walks._contains(line.oid, data), walks.dotted(line.oid))
                if isinstance(line.value, bytes):
                    self.assertNotIn(data, line.value)
            if line.tag == walks.OID:
                self.assertFalse(walks._contains(line.value, packed[0]))
        # The documentation ranges stand where the originals stood.
        self.assertIn("|64|192.0.2.", text)
        self.assertIn(".1.2.32.1.13.184.", text)  # 2001:db8:: in FRR's index
        self.assertIn("|2|64496", text)
        self.assertIn("|2|65536", text)

    def test_the_walk_keeps_its_table_structure(self):
        before = device()
        _, out = self.run_device(before)
        self.assertEqual(len(out), len(before))
        # Each object keeps its column, the length of its index, and its type.
        def shape(walk):
            return sorted((l.oid[:10], len(l.oid), l.tag) for l in walk)

        self.assertEqual(shape(out), shape(before))
        # It still reads as snmprec, sorted, as the simulator and RecordedWalk read it.
        again = walks.read_snmprec(serialised(out))
        self.assertEqual([l.oid for l in again], sorted(l.oid for l in out))

    def test_the_same_original_gets_the_same_replacement_in_each_place(self):
        anonymiser, out = self.run_device()
        new = ipaddress.IPv4Address(anonymiser.address(ipaddress.IPv4Address(PEER).packed))
        by_oid = {walks.dotted(l.oid): l for l in out}
        self.assertEqual(by_oid[f"1.3.6.1.2.1.15.3.1.7.{new}"].value, new.packed)
        self.assertIn(f"1.3.6.1.3.5.1.1.2.1.13.1.1.{new}", by_oid)
        self.assertEqual(by_oid[f"1.3.6.1.3.5.1.1.2.1.5.1.1.{new}"].value, new.packed)
        self.assertIn(f"1.3.6.1.2.1.4.34.1.3.1.4.{new}", by_oid)
        pointer = by_oid[f"1.3.6.1.2.1.4.34.1.5.1.4.{new}"].value
        self.assertEqual(walks.dotted(pointer), f"1.3.6.1.2.1.4.32.1.5.1.1.4.{new}.24")
        self.assertIn(f"/usr/bin/peer --to {new} --as AS64496", serialised(out))
        # The VRF in the string index and as the value.
        vrf = anonymiser.text(VRF.encode(), "name")
        self.assertEqual(len(vrf), len(VRF))
        self.assertEqual(
            by_oid[f"1.3.6.1.4.1.9.9.468.1.1.1.2.{len(VRF)}.{'.'.join(map(str, vrf))}"].value, vrf
        )
        # The host name in sysName and inside sysDescr.
        host = anonymiser.text(HOST.encode(), "name").decode()
        self.assertIn(host, by_oid["1.3.6.1.2.1.1.1.0"].value.decode())
        # Across devices, through the map: a second walk that names the peer gets the same.
        _, other = self.run_device([ip("1.3.6.1.2.1.15.4.0", PEER)], anonymiser.map)
        self.assertEqual(other[0].value, new.packed)

    def test_each_field_of_the_checklist_is_dropped_and_named_in_the_report(self):
        walk = [octets("1.3.6.1.2.1.1.5.0", "sw")]
        walk += [octets(walks.dotted(root) + ".1.1", "secret") for root, _ in CHECKLIST.drop]
        anonymiser, out = self.run_device(walk)
        self.assertEqual([walks.dotted(l.oid) for l in out], ["1.3.6.1.2.1.1.5.0"])
        report = anonymiser.report.text()
        for _, name in CHECKLIST.drop:
            self.assertIn(f"{name}: 1 object(s)", report)
        names = " ".join(name for _, name in CHECKLIST.drop)
        for field in ("entLogicalCommunity", "hrSWRunParameters", "NET-SNMP-EXTEND-MIB",
                      "SNMP-COMMUNITY-MIB"):
            self.assertIn(field, names)
        self.assertNotIn("secret", report)

    def test_an_original_the_rules_miss_is_a_leak_and_nothing_is_written(self):
        # A vendor table of no rule with the VRF's name as an implied index.
        walk = device() + [number(f"1.3.6.1.4.1.99999.1.1.2.{arcs(VRF)}", 1)]
        anonymiser = walks.Anonymiser(CHECKLIST)
        with self.assertRaises(walks.Leak) as raised:
            anonymiser.run({"router.snmprec": walk})
        self.assertIn("1.3.6.1.4.1.99999.1.1.2.", str(raised.exception))
        self.assertNotIn(VRF, anonymiser.report.text())

    def test_the_report_holds_no_original(self):
        anonymiser, _ = self.run_device()
        report = anonymiser.report.text()
        for original in ORIGINAL_TEXT:
            self.assertNotIn(original, report)

    def test_a_secret_the_map_knows_as_a_description_is_replaced_in_every_column(self):
        anonymiser = walks.Anonymiser(CHECKLIST)
        alias = "1.3.6.1.2.1.31.1.1.1.18.1"
        vendor = "1.3.6.1.4.1.99999.1.1.3.1"
        first = anonymiser.run({"a.snmprec": [octets(alias, "Camera at the gate")]})["a.snmprec"]
        anonymiser = walks.Anonymiser(CHECKLIST, anonymiser.map)
        anonymiser.secrets = [b"Camera at the gate"]
        out = anonymiser.run({"a.snmprec": [octets(alias, "Camera at the gate"),
                                            octets(vendor, "Camera at the gate")]})["a.snmprec"]
        self.assertEqual(out[0].value, first[0].value)
        self.assertEqual(out[1].value, first[0].value)


class Checklist(unittest.TestCase):
    def test_the_scenarios_add_their_addresses_as_numbers_and_indexes(self):
        self.assertEqual(CHECKLIST.category(parse_oid("1.3.6.1.3.5.1.1.2.1.10.1.1.1.2.3.4")), "as")
        self.assertEqual(CHECKLIST.category(parse_oid("1.3.6.1.3.5.1.1.2.1.3.1.1.1.2.3.4")),
                         "address")
        self.assertEqual(CHECKLIST.category(parse_oid("1.3.6.1.2.1.2.2.1.6.1")), "mac")
        self.assertEqual(CHECKLIST.entry(parse_oid("1.3.6.1.2.1.4.34.1.3.1.4.1.2.3.4"))[1],
                         ["inet-address"])
        scenarios = {name for name, _, _ in CHECKLIST.contexts}
        self.assertEqual(scenarios,
                         {"cisco-context-mapping", "junos-routing-instances", "fortigate-vdoms"})

    def test_the_contexts_are_those_the_profiles_scenarios_name(self):
        walk = [
            octets(f"1.3.6.1.4.1.9.9.468.1.1.1.2.3.{arcs('red')}", "RED"),
            octets("1.3.6.1.4.1.12356.101.3.2.1.1.2.1", "root"),
        ]
        self.assertEqual(walks.context_names(CHECKLIST, ["cisco-context-mapping"], walk), [b"red"])
        self.assertEqual(walks.context_names(CHECKLIST, ["fortigate-vdoms"], walk), [b"root"])
        self.assertEqual(walks.context_names(CHECKLIST, ["system-info"], walk), [])


class NetSnmp(unittest.TestCase):
    def test_the_output_of_snmpbulkwalk_reads_as_snmprec(self):
        text = (
            ".1.3.6.1.2.1.1.1.0 = Hex-STRING: 4C 69 6E 75 78 20 68 6F 73 74 20 36 2E 31 2E 30 \n"
            "20 78 38 36 5F 36 34 \n"
            ".1.3.6.1.2.1.1.3.0 = 95863\n"
            ".1.3.6.1.2.1.1.2.0 = OID: .1.3.6.1.4.1.8072.3.2.10\n"
            ".1.3.6.1.2.1.2.2.1.6.1 = \"\"\n"
            ".1.3.6.1.2.1.4.20.1.1.192.0.2.1 = IpAddress: 192.0.2.1\n"
            ".1.3.6.1.2.1.31.1.1.1.6.1 = Counter64: 18446744073709551615\n"
            ".1.3.6.1.2.1.2.2.1.10.1 = Counter32: 7\n"
            ".1.3.6.1.2.1.2.2.1.5.1 = Gauge32: 1000\n"
            ".1.3.6.1.2.1.2.2.1.3.1 = INTEGER: -24\n"
            ".1.3.6.1.4.1.2021.10.1.6.1 = Opaque: Float: 1.500000\n"
            ".1.3.6.1.2.1.1.9.9 = No more variables left in this MIB View\n"
        )
        lines = walks.read_netsnmp(text)
        self.assertEqual(
            walks.write_snmprec(lines),
            "1.3.6.1.2.1.1.1.0|4|Linux host 6.1.0 x86_64\n"
            "1.3.6.1.2.1.1.2.0|6|1.3.6.1.4.1.8072.3.2.10\n"
            "1.3.6.1.2.1.1.3.0|67|95863\n"
            "1.3.6.1.2.1.2.2.1.3.1|2|-24\n"
            "1.3.6.1.2.1.2.2.1.5.1|66|1000\n"
            "1.3.6.1.2.1.2.2.1.6.1|4|\n"
            "1.3.6.1.2.1.2.2.1.10.1|65|7\n"
            "1.3.6.1.2.1.4.20.1.1.192.0.2.1|64|192.0.2.1\n"
            "1.3.6.1.2.1.31.1.1.1.6.1|70|18446744073709551615\n"
            "1.3.6.1.4.1.2021.10.1.6.1|68x|9f78043fc00000\n",
        )


class FakeAgent:
    """An agent of an in-memory tree that counts what it is asked."""

    def __init__(self, oids):
        self.oids = sorted(parse_oid(o) for o in oids)
        self.walked = []

    def bulkwalk(self, root):
        self.walked.append(root)
        return [Line(o, walks.INTEGER, 1) for o in self.oids if walks.under(o, root)]

    def next(self, oid):
        return next((o for o in self.oids if o > oid), None)


class Capture(unittest.TestCase):
    def test_the_walk_goes_around_the_large_tables(self):
        agent = FakeAgent([
            "1.3.6.1.2.1.1.5.0", "1.3.6.1.2.1.4.1.0", "1.3.6.1.2.1.4.20.1.1.1",
            "1.3.6.1.2.1.4.24.4.1.1.1", "1.3.6.1.2.1.4.24.7.1.1.2", "1.3.6.1.2.1.4.34.1.3.1",
            "1.3.6.1.2.1.15.3.1.2.1", "1.3.6.1.2.1.15.6.1.1.1", "1.3.6.1.4.1.9.1",
        ])
        large = [o for o, _ in CHECKLIST.large]
        got = [walks.dotted(l.oid) for l in walks.walk(agent, (1,), large)]
        self.assertEqual(got, [
            "1.3.6.1.2.1.1.5.0", "1.3.6.1.2.1.4.1.0", "1.3.6.1.2.1.4.20.1.1.1",
            "1.3.6.1.2.1.4.34.1.3.1", "1.3.6.1.2.1.15.3.1.2.1", "1.3.6.1.4.1.9.1",
        ])
        for root in agent.walked:
            self.assertFalse(any(walks.under(o, root) for o in large), walks.dotted(root))

    def test_credentials_stay_off_the_command_line(self):
        for option in ("-c", "-cpublic", "-u", "-A", "-X", "-Y"):
            with self.assertRaises(SystemExit):
                walks.refuse_credentials(["-v", "2c", option, "x", "192.0.2.1"])
        walks.refuse_credentials(["-v", "3", "-l", "authPriv", "-Cr10", "192.0.2.1"])

    def test_credentials_come_from_a_private_file_or_the_environment(self):
        with tempfile.TemporaryDirectory() as d:
            conf = Path(d) / "c.conf"
            conf.write_text("defVersion 3\ndefSecurityName monitor\ndefAuthPassphrase pass-auth\n"
                            "defPrivPassphrase pass-priv\n")
            os.chmod(conf, 0o644)
            with self.assertRaises(SystemExit):
                walks.credentials(str(conf), {})
            os.chmod(conf, 0o600)
            directives = walks.credentials(str(conf), {})
        self.assertEqual(walks.secrets_of(directives), [b"monitor", b"pass-auth", b"pass-priv"])
        directives = walks.credentials(None, {"WALKS_COMMUNITY": "community"})
        self.assertEqual(directives, [("defCommunity", "community"), ("defVersion", "2c")])
        self.assertEqual(walks.secrets_of(directives), [b"community"])

    def test_the_agent_reads_its_credentials_from_a_private_snmp_conf(self):
        agent = walks.Agent(["192.0.2.1"], [("defCommunity", "community")], None, "2c")
        try:
            conf = Path(agent.dir) / "snmp.conf"
            self.assertEqual(conf.read_text(), "defCommunity community\n")
            self.assertEqual(stat.S_IMODE(conf.stat().st_mode), 0o600)
            self.assertEqual(stat.S_IMODE(Path(agent.dir).stat().st_mode), 0o700)
            self.assertEqual(agent.env["SNMPCONFPATH"], agent.dir)
            self.assertNotIn("community", " ".join(agent.options))
        finally:
            agent.close()
        self.assertFalse(Path(agent.dir).exists())


LOCAL_MAC = bytes.fromhex("0a1b2c3d4e5f")  # locally administered: bit 1 of the first octet
NEIGHBOUR = bytes.fromhex("00163e0a0b0c")
FDB = bytes.fromhex("00505612ab34")


def mac_arcs(mac):
    return ".".join(map(str, mac))


class MacAddresses(unittest.TestCase):
    def run_walk(self, walk):
        anonymiser = walks.Anonymiser(CHECKLIST)
        return anonymiser, anonymiser.run({"host.snmprec": walk})["host.snmprec"]

    def test_a_locally_administered_address_is_replaced_whole(self):
        anonymiser, out = self.run_walk([
            octets("1.3.6.1.2.1.2.2.1.6.2", LOCAL_MAC), octets("1.3.6.1.2.1.2.2.1.6.3", MAC),
        ])
        local, universal = out[0].value, out[1].value
        self.assertEqual(local[:5], bytes.fromhex("00005e0053"))
        self.assertNotIn(LOCAL_MAC[:3], local)
        self.assertEqual(universal[:3], MAC[:3])  # the vendor's prefix stays
        self.assertNotEqual(universal, MAC)

    def test_every_mac_of_a_neighbour_table_an_index_lldp_and_the_engine_id_is_replaced(self):
        engine = bytes.fromhex("80001f8803") + NEIGHBOUR
        walk = [
            octets(f"1.3.6.1.2.1.4.22.1.2.2.{PEER}", NEIGHBOUR),
            octets(f"1.3.6.1.2.1.4.35.1.4.2.1.4.{PEER}", NEIGHBOUR),
            octets(f"1.3.6.1.2.1.3.1.1.2.2.1.{PEER}", NEIGHBOUR),
            number(f"1.3.6.1.2.1.17.4.3.1.2.{mac_arcs(FDB)}", 7),
            octets(f"1.3.6.1.2.1.17.4.3.1.1.{mac_arcs(FDB)}", FDB),
            number(f"1.3.6.1.2.1.17.7.1.2.2.1.2.10.{mac_arcs(FDB)}", 7),
            number("1.0.8802.1.1.2.1.4.1.1.4.0.2.1", 4),
            octets("1.0.8802.1.1.2.1.4.1.1.5.0.2.1", LOCAL_MAC),
            number("1.0.8802.1.1.2.1.4.1.1.6.0.2.1", 3),
            octets("1.0.8802.1.1.2.1.4.1.1.7.0.2.1", MAC),
            octets("1.3.6.1.6.3.10.2.1.1.0", engine),
            # Embedded in a longer value, and written in text.
            octets("1.3.6.1.4.1.99999.1.1.2.1", b"\x01\x02" + MAC + b"\x00"),
            octets("1.3.6.1.4.1.99999.1.1.3.1", "seen at 00:16:3e:0a:0b:0c on eth0"),
        ]
        _, out = self.run_walk(walk)
        text = serialised(out)
        for mac in (NEIGHBOUR, FDB, LOCAL_MAC, MAC):
            self.assertNotIn(mac.hex(), text)
            self.assertNotIn(mac_arcs(mac), text)
        self.assertNotIn("00:16:3e:0a:0b:0c", text)
        self.assertIn("|4x|80001f8803", text)  # the engine id keeps its enterprise and format

    def test_the_leak_search_finds_a_mac_inside_a_value_and_in_an_index(self):
        anonymiser = walks.Anonymiser(CHECKLIST)
        anonymiser._file = "host.snmprec"
        found = {"address": set(), "text": set(), "description": set(), "as": set(), "mac": {MAC},
                 "engine": set()}
        anonymiser.columns = {"host.snmprec": walks.Columns(CHECKLIST, [
            parse_oid(f"1.3.6.1.4.1.99999.1.1.2.{mac_arcs(MAC)}"),
            parse_oid(f"1.3.6.1.4.1.99999.1.1.3.{mac_arcs(MAC)}"),
        ])}
        leaks = anonymiser._leaks(found, {"host.snmprec": [
            octets(f"1.3.6.1.4.1.99999.1.1.2.{mac_arcs(MAC)}", b"\x00" + MAC + b"\x00"),
            number(f"1.3.6.1.4.1.99999.1.1.3.{mac_arcs(MAC)}", 1),
        ]})
        self.assertTrue(any("a MAC address in an OID" in l for l in leaks), leaks)
        self.assertTrue(any(l.endswith(": a MAC address") for l in leaks), leaks)

    def test_a_mac_spelled_as_bare_hex_in_text_is_replaced_and_searched(self):
        anonymiser = walks.Anonymiser(CHECKLIST)
        phys = "1.3.6.1.2.1.2.2.1.6.1"
        vendor = "1.3.6.1.4.1.99999.1.1.4.0"
        out = anonymiser.run({"a.snmprec": [
            Line(parse_oid(phys), walks.OCTETS, MAC),
            octets(vendor, MAC.hex()),
            octets(vendor + ".1", MAC.hex().upper()),
        ]})["a.snmprec"]
        new = out[0].value.hex()
        self.assertNotEqual(new, MAC.hex())
        self.assertEqual(out[1].value, new.encode())
        self.assertEqual(out[2].value, new.upper().encode())
        found = {"address": set(), "text": set(), "description": set(), "as": set(), "mac": {MAC},
                 "engine": set()}
        anonymiser.columns = {"a.snmprec": walks.Columns(CHECKLIST, [parse_oid(vendor)])}
        leaks = anonymiser._leaks(found, {"a.snmprec": [octets(vendor, "id " + MAC.hex())]})
        self.assertTrue(any("a MAC address as hex in text" in l for l in leaks), leaks)


class EngineIds(unittest.TestCase):
    def run_walk(self, walk):
        anonymiser = walks.Anonymiser(CHECKLIST)
        return anonymiser, anonymiser.run({"agent.snmprec": walk})["agent.snmprec"]

    def test_the_data_of_an_engine_id_is_replaced_whatever_its_format(self):
        mac_format = bytes.fromhex("800000090300a0b1c2d3e4f5")  # format 3, a MAC known nowhere else
        text_format = bytes.fromhex("8000000904") + b"edge-router-07"  # format 4, text
        for engine in (mac_format, text_format):
            _, out = self.run_walk([octets("1.3.6.1.6.3.10.2.1.1.0", engine)])
            new = out[0].value
            self.assertEqual(len(new), len(engine))
            self.assertEqual(new[:5], engine[:5])  # the enterprise and the format stay
            self.assertNotIn(engine[5:].hex(), serialised(out))
            self.assertNotIn("edge-router-07", serialised(out))
            self.assertNotIn(engine[5:], new)

    def test_the_same_engine_id_in_a_value_and_an_index_gets_the_same_replacement(self):
        engine = bytes.fromhex("800000090300a0b1c2d3e4f5")
        index = f"{len(engine)}.{'.'.join(map(str, engine))}.4.{arcs('user')}"
        anonymiser = walks.Anonymiser(CHECKLIST)
        anonymiser.checklist = walks.Checklist(
            replace=dict(CHECKLIST.replace),
            index={parse_oid("1.3.6.1.4.1.99999.2.1"): (["engine-id", "string"], "test")},
        )
        out = anonymiser.run({"a.snmprec": [
            octets("1.3.6.1.6.3.10.2.1.1.0", engine),
            number(f"1.3.6.1.4.1.99999.2.1.3.{index}", 1),
        ]})["a.snmprec"]
        new = anonymiser.engine(engine)
        self.assertEqual(out[0].value, new)
        self.assertEqual(out[1].oid[11:11 + len(new)], tuple(new))

    def test_an_engine_id_left_inside_another_value_is_a_leak(self):
        engine = bytes.fromhex("800000090300a0b1c2d3e4f5")
        anonymiser = walks.Anonymiser(CHECKLIST)
        with self.assertRaises(walks.Leak):
            anonymiser.run({"a.snmprec": [
                octets("1.3.6.1.6.3.10.2.1.1.0", engine),
                octets("1.3.6.1.4.1.99999.3.1.0", b"\x00" + engine[5:] + b"\x00"),
            ]})


class IndexPart(unittest.TestCase):
    def test_a_router_id_of_1_1_1_1_refuses_no_row_whose_entry_holds_those_arcs(self):
        # entSensorType of ENTITY-SENSOR-MIB, 1.3.6.1.2.1.99.1.1.1.1, and Cisco's router id.
        walk = [
            ip("1.3.6.1.2.1.15.4.0", "1.1.1.1"),
            number("1.3.6.1.2.1.99.1.1.1.1.1001", 8),
            number("1.3.6.1.2.1.99.1.1.1.2.1001", 9),
            number("1.3.6.1.2.1.99.1.1.1.1.1002", 8),
            number("1.3.6.1.2.1.99.1.1.1.2.1002", 9),
        ]
        anonymiser = walks.Anonymiser(CHECKLIST)
        out = anonymiser.run({"router.snmprec": walk})["router.snmprec"]
        self.assertEqual([l.oid for l in out[1:]], [l.oid for l in walk[1:]])

    def test_the_fallback_rewrites_the_index_alone_never_a_column(self):
        # A vendor table no rule declares, whose column arcs spell a known address, and a row
        # whose index is that address.
        known = "10.1.1.1"
        walk = [ip("1.3.6.1.2.1.15.4.0", known)]
        for column in (1, 2):
            walk.append(number(f"1.3.6.1.4.1.99999.10.1.1.1.{column}.{known}", 1))
        anonymiser = walks.Anonymiser(CHECKLIST)
        out = anonymiser.run({"router.snmprec": walk})["router.snmprec"]
        new = str(ipaddress.IPv4Address(anonymiser.address(ipaddress.IPv4Address(known).packed)))
        self.assertEqual([walks.dotted(l.oid) for l in out[1:]],
                         [f"1.3.6.1.4.1.99999.10.1.1.1.{c}.{new}" for c in (1, 2)])

    def test_the_structure_check_refuses_a_changed_column(self):
        anonymiser = walks.Anonymiser(CHECKLIST)
        before = [number("1.3.6.1.4.1.99999.10.1.1.5.7", 1), number("1.3.6.1.4.1.99999.10.1.2.5.7", 1)]
        anonymiser.columns = {"f": walks.Columns(CHECKLIST, [l.oid for l in before])}
        after = [number("1.3.6.1.4.1.99999.10.1.3.5.7", 1), before[1]]
        with self.assertRaises(AssertionError):
            anonymiser._structure({"f": before}, {"f": after})

    def test_an_ipv4_original_inside_a_replaced_ipv6_index_is_no_leak(self):
        # 2001:db8:0:1::4, a replacement, holds the octets 1.0.0.0; the walk has 1.0.0.0 as well.
        v6 = ipaddress.IPv6Address("2001:db8:0:1::4").packed
        anonymiser = walks.Anonymiser(CHECKLIST, {"address": {"fd" + "00" * 15: v6.hex()}})
        anonymiser._file = "host.snmprec"
        found = {"address": {bytes([1, 0, 0, 0]), bytes([192, 168, 1, 2])}, "text": set(),
                 "description": set(), "as": set(), "mac": set(), "engine": set()}
        v6 = ".".join(map(str, v6))
        v4 = "192.168.1.2"
        oids = [f"1.3.6.1.2.1.4.34.1.3.2.16.{v6}", f"1.3.6.1.2.1.4.34.1.3.1.4.{v4}"]
        anonymiser.columns = {"host.snmprec": walks.Columns(CHECKLIST, [parse_oid(o) for o in oids])}
        leaks = anonymiser._leaks(found, {"host.snmprec": [number(o, 1) for o in oids]})
        self.assertEqual([l for l in leaks if "2.16.32.1" in l], [], leaks)
        self.assertTrue(any("1.4.192.168.1.2: an address in an OID" in l for l in leaks), leaks)

    def test_an_ipv4_original_inside_a_kept_ipv6_index_is_a_leak(self):
        # 2001:db8::c0a8:102 is kept as it stands, and it holds the original 192.168.1.2.
        anonymiser = walks.Anonymiser(CHECKLIST)
        anonymiser._file = "host.snmprec"
        found = {"address": {bytes([192, 168, 1, 2])}, "text": set(), "description": set(),
                 "as": set(), "mac": set(), "engine": set()}
        v6 = ".".join(map(str, ipaddress.IPv6Address("2001:db8::c0a8:102").packed))
        oids = [f"1.3.6.1.2.1.4.34.1.3.2.16.{v6}", f"1.3.6.1.2.1.4.34.1.4.2.16.{v6}"]
        anonymiser.columns = {"host.snmprec": walks.Columns(CHECKLIST, [parse_oid(o) for o in oids])}
        leaks = anonymiser._leaks(found, {"host.snmprec": [number(o, 1) for o in oids]})
        self.assertTrue(any("an address in an OID" in l for l in leaks), leaks)

    def test_an_ipv4_original_in_an_index_the_tool_cannot_place_is_a_leak(self):
        anonymiser = walks.Anonymiser(CHECKLIST)
        anonymiser._file = "host.snmprec"
        found = {"address": {bytes([192, 168, 1, 2])}, "text": set(), "description": set(),
                 "as": set(), "mac": set(), "engine": set()}
        oid = "1.3.6.1.4.1.99999.1.1.7.1.1.1.4.192.168.1.2"
        anonymiser.columns = {"host.snmprec": walks.Columns(CHECKLIST, [parse_oid(oid)])}
        self.assertIsNone(anonymiser.columns["host.snmprec"].start(parse_oid(oid)))
        leaks = anonymiser._leaks(found, {"host.snmprec": [number(oid, 1)]})
        self.assertTrue(any("an address in an OID" in l for l in leaks), leaks)

    def test_a_mac_as_text_in_an_index_string_is_replaced_and_searched(self):
        anonymiser = walks.Anonymiser(CHECKLIST)
        phys = "1.3.6.1.2.1.2.2.1.6.1"
        arcs = lambda text: f"{len(text)}." + ".".join(str(b) for b in text.encode())
        rows = [f"1.3.6.1.4.1.99999.1.1.{c}.{arcs(MAC.hex())}" for c in (2, 3)]
        out = anonymiser.run({"a.snmprec": [Line(parse_oid(phys), walks.OCTETS, MAC)]
                              + [number(r, 1) for r in rows]})["a.snmprec"]
        new = out[0].value.hex()
        self.assertTrue(out[1].oid[-12:] == tuple(new.encode()), out[1])
        found = {"address": {bytes([192, 168, 1, 2])}, "text": set(), "description": set(),
                 "as": set(), "mac": {MAC}, "engine": set()}
        left = [f"1.3.6.1.4.1.99999.1.1.{c}.{arcs('00:50:56:9a:1b:2c')}" for c in (2, 3)]
        left += [f"1.3.6.1.4.1.99999.1.2.{c}.{arcs('192.168.1.2')}" for c in (2, 3)]
        anonymiser.columns = {"a.snmprec": walks.Columns(CHECKLIST, [parse_oid(o) for o in left])}
        leaks = anonymiser._leaks(found, {"a.snmprec": [number(o, 1) for o in left]})
        self.assertEqual(sum("in a string of an OID" in l for l in leaks), 4, leaks)


class HomePaths(unittest.TestCase):
    def test_a_home_directory_is_rewritten_in_values_and_indexes(self):
        path = "/home/alice/.vscode-server/bin/node"
        walk = [
            octets("1.3.6.1.2.1.25.4.2.1.4.7", path),
            octets("1.3.6.1.2.1.25.4.2.1.2.7", "node"),
            octets("1.3.6.1.2.1.25.2.3.1.3.40", "/root/.cache"),
            octets("1.3.6.1.2.1.25.2.3.1.4.40", b"\x00"),
            # A path in an index no rule declares, as nsLoggingTable held it.
            number(f"1.3.6.1.4.1.99999.7.1.2.{len(path)}.{arcs(path)}", 1),
            number(f"1.3.6.1.4.1.99999.7.1.3.{len(path)}.{arcs(path)}", 1),
        ]
        anonymiser = walks.Anonymiser(CHECKLIST)
        out = serialised(anonymiser.run({"host.snmprec": walk})["host.snmprec"])
        for original in ("alice", ".vscode-server", ".cache", arcs("alice")):
            self.assertNotIn(original, out)
        self.assertIn("|/home/", out)
        self.assertIn("|/root/", out)

    def test_the_logging_table_of_net_snmp_is_dropped(self):
        roots = [walks.dotted(root) for root, _ in CHECKLIST.drop]
        self.assertIn("1.3.6.1.4.1.8072.1.7", roots)


class Curation(unittest.TestCase):
    def test_the_options_keep_the_lab_and_drop_the_container(self):
        walk = [
            octets("1.3.6.1.2.1.1.1.0", "Linux h 6.8.9-100.fc40.x86_64 #1 SMP PREEMPT_DYNAMIC x86_64"),
            octets("1.3.6.1.2.1.25.4.2.1.2.10", "snmpd"),
            octets("1.3.6.1.2.1.25.4.2.1.4.10", "/usr/sbin/snmpd"),
            number("1.3.6.1.2.1.25.5.1.1.1.10", 5),
            octets("1.3.6.1.2.1.25.4.2.1.2.11", "claude"),
            octets("1.3.6.1.2.1.25.4.2.1.4.11", "/home/x/claude"),
            number("1.3.6.1.2.1.25.5.1.1.1.11", 5),
            octets("1.3.6.1.2.1.25.2.3.1.3.1", "/"),
            octets("1.3.6.1.2.1.25.2.3.1.3.2", "/workspaces/project"),
            number("1.3.6.1.2.1.25.2.3.1.5.2", 9),
            octets("1.3.6.1.2.1.25.3.8.1.2.2", "/run/secrets"),
            octets("1.3.6.1.2.1.25.6.3.1.2.1", "a"),
            octets("1.3.6.1.2.1.25.6.3.1.2.2", "b"),
            octets("1.3.6.1.2.1.25.6.3.1.2.3", "c"),
            octets("1.3.6.1.2.1.25.3.2.1.3.1", "Intel(R) Core(TM) i5-8250U"),
            octets("1.3.6.1.2.1.25.4.2.1.4.12", "/lib/modules/6.8.9-100.fc40.x86_64"),
        ]
        curation = walks.Curation(
            keep_processes={b"snmpd"}, drop_mounts=[b"/workspaces", b"/run/secrets"],
            keep_installed=2, neutral_kernel=True,
            replace_text=[(b"Intel(R) Core(TM) i5-8250U", b"Intel(R) Processor")],
        )
        report = walks.Report()
        out = serialised(curation.apply(walk, report))
        for gone in ("claude", "/home/x", ".2.3.1.5.2|", "/workspaces", "/run/secrets", "|c\n",
                     "6.8.9", "PREEMPT", "i5-8250U", ".25.5.1.1.1.11|"):
            self.assertNotIn(gone, out)
        self.assertIn("Linux h 6.1.0 #1 SMP x86_64", out)
        self.assertIn("/lib/modules/6.1.0", out)
        self.assertIn("|snmpd\n", out)
        self.assertTrue(report.curated)


class Files(unittest.TestCase):
    def test_the_walks_the_map_and_the_report_are_private_and_the_map_holds_no_secret(self):
        with tempfile.TemporaryDirectory() as d:
            args = argparse.Namespace(
                map=f"{d}/m/map.json", out=f"{d}/out", report=f"{d}/report.txt",
                keep_processes=None, drop_mounts=None, keep_installed=None,
                neutral_kernel=False, replace_text=[],
            )
            with contextlib.redirect_stdout(io.StringIO()):
                code = walks.anonymise_files(
                    {"router.snmprec": device()}, [COMMUNITY.encode()], args, CHECKLIST)
            self.assertEqual(code, 0)
            for path in (f"{d}/m/map.json", f"{d}/out/router.snmprec", f"{d}/report.txt"):
                self.assertEqual(stat.S_IMODE(os.stat(path).st_mode), 0o600, path)
            for path in (f"{d}/m", f"{d}/out"):
                self.assertEqual(stat.S_IMODE(os.stat(path).st_mode), 0o700, path)
            mapping = Path(f"{d}/m/map.json").read_text()
            self.assertNotIn(COMMUNITY.encode().hex(), mapping)
            self.assertNotIn('"secret"', mapping)

    def test_a_context_names_no_path(self):
        self.assertEqual(walks.context_of("r@x2e2e2f6574630a.snmprec"), ("r", b"../etc\n"))
        self.assertEqual(walks.file_of("r", b"../etc\n"), "r@x2e2e2f6574630a.snmprec")
        self.assertEqual(walks.file_of("r", b"RED"), "r@RED.snmprec")
        for bad in ("r@../x.snmprec", "r@a/b.snmprec", "r@a..b.snmprec"):
            with self.assertRaises(SystemExit):
                walks.context_of(bad)


class Ranges(unittest.TestCase):
    def test_the_loopback_network_stays(self):
        for address in ("127.0.0.1", "127.0.0.2", "127.1.2.3"):
            self.assertTrue(walks.kept_address(ipaddress.IPv4Address(address).packed))

    def test_the_spill_of_ipv4_addresses_ends_with_an_error(self):
        anonymiser = walks.Anonymiser(CHECKLIST)
        anonymiser.map["counters"]["v4"] = 762 + walks.V4_OVERFLOW.num_addresses
        with self.assertRaises(walks.Leak):
            anonymiser.address(ipaddress.IPv4Address("10.9.9.9").packed)

    def test_a_description_is_replaced_in_its_column_alone(self):
        walk = [octets("1.3.6.1.2.1.1.6.0", "Unknown"),
                octets("1.3.6.1.4.1.2021.13.16.2.1.2.42", "Unknown")]
        out = walks.Anonymiser(CHECKLIST).run({"h.snmprec": walk})["h.snmprec"]
        self.assertNotEqual(out[0].value, b"Unknown")
        self.assertEqual(out[1].value, b"Unknown")


if __name__ == "__main__":
    unittest.main()
