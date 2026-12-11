"""Runs the Rust hub in MySQL mode beside a Rust edge node, and Icinga Web 2 on the hub's socket.

    python3 crates/imedge-contract-tests/rust-hub.py [--workdir DIR] [--binary PATH]
        [--hub-binary PATH] [--contract-binary PATH] [--web] [--suite run|skip] [--keep]

Ticket 19 of the hub. The script starts, of its own and on the loopback alone:

- a MariaDB with the PHP hub's schema of the PHP baseline, as `bench/baseline.py` starts it for
  the hub's benchmark in MySQL mode, holding the rows Icinga Web 2 writes: the edge node `EDGE`,
  the credential `public`, the device `DEVICE` at 127.0.0.1:26101, which snmpsim answers with the
  sample data of `bench/sampledata.py`, and the silent target `SILENT` at 127.0.0.1:26199, both in
  the lifecycle "Business as usual", at the addresses of the contract fixture, which the cases of
  the walks and the scenarios name, so that neither `php-node.py` nor `rust-node.py` may run
  beside it;
- the discovery responders of `php-node.py` at 127.203.0.1-3:161, through a relay that needs sudo;
- the Rust hub of `--hub-binary`, a build with the Cargo feature `mysql`, on that database, with
  its local socket at `[hub] socket` (API-mysql-hub-serves-local-socket §2), its own metric store
  of `[icinga]` with one RRD file, and a comparison of the database every 10 seconds;
- the Rust edge node of `--binary`, linked to the hub over the hub link, with its metric store.

Once the edge node wrote an RRD file of the device and a few values into it, the whole
compatibility contract suite runs against the hub's socket, through `imedge-contract`: every case
that names a target with the edge node as the target, the walks, the scenarios, and the discovery
included, which `crates/imedge-hub/tests/local_socket.rs` leaves out; then the cases of the hub's
own methods with the hub as the node. The case `peer-link*` needs a peer link of the PHP mesh,
which the hub does not have, and does not run. It prints each case with its outcome, and the hub's
cases that fail must be the deviations `HUB_DEVIATIONS` exactly, which the architecture overview
lists with their reasons. `imedge-contract` skips a case that names a fixture variable the script
does not set, such as `largeDeviceAddress`, since the bench holds no device whose table passes
the bound of an answer; the script prints it as `skip`. The skipped cases must be the expected
skips `EDGE_SKIPS` exactly, and the hub's none; the script names each other skip and fails.

With --web it serves Icinga Web 2 of `bench/icingaweb2.sh` (installed beforehand into
`.scratch/icingaweb2`) on that database and on the hub's socket, and drives it over HTTP, as
criteria 6 and 7 of the ticket ask:

- it opens the views of the nodes and of the device;
- it stores a target through the module's form and measures how long the edge node takes to
  apply an assignment with it, after the form answered, which the module answers once its calls
  `inventory.shipConfigFor*` and `snmp.triggerScenario` came back; within 5 seconds;
- it opens a graph of an RRD file of the edge node, which the module asks the hub's socket for
  with the edge node's metric store as the target, and which must come back as an image;
- it deletes the target through the form; the edge node drops it at the hub's next comparison,
  since the module calls nothing after a delete;
- it runs the module's discovery command `icingacli imedge discovery run --auto-inventory` with a
  rule of the three responders, which stores a target for each and ships them, so that the edge
  node applies an assignment with them; then deletes one through the form, and the edge node
  drops it.

The module asks the fixed path /run/imedge/node.sock and its database at /run/mysqld/mysqld.sock,
so `icingaweb2.sh` links both with sudo; the script puts back the links it found there at the end.
It stops every process it started and leaves no database but its own, under its working
directory. With --suite skip it leaves the suite out, and with --keep it keeps everything running
at the end until Ctrl-C or SIGTERM, for a look by hand; the links stay changed until then. It
writes `report.json` into the working directory and exits 0 when every step holds.

Verifies: API-mysql-hub-serves-local-socket, API-icinga-via-compat-adapter, Q-5
Verifies: ARC-php-schema-in-shared-crate, API-hub-link-drops-deleted-nodes
"""

import argparse
import getpass
import html.parser
import http.cookiejar
import importlib.util
import json
import os
import re
import shutil
import signal
import socket as socketlib
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench"))

import baseline  # noqa: E402

EDGE = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f44"
EDGE_NAME = "rust-hub-edge"
EDGE_STORE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e3b"
HUB_STORE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e3c"
CREDENTIAL = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e31"
DEVICE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e32"
SILENT = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e33"
RULE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e35"
# The addresses of the contract fixture, as `php-node.py` and `rust-node.py` hold them.
DEVICE_ADDRESS = "127.0.0.1:26101"
# The target the form stores, at a second address of the same simulator.
FORM_ADDRESS = "127.0.0.1:26102"
SILENT_ADDRESS = "127.0.0.1:26199"
# The lifecycle "Business as usual" and the environment "Production" of the PHP hub's schema.
BUSINESS = "d71539b650f25ccf804f2980b8d8217b"
PRODUCTION = "b8ac93707916500d8d5f49a769f51ad4"
# The RRD file of the hub's own metric store, relative to its data directory, and its source.
HUB_FILE = "aa/aa000000-0000-4000-8000-000000000001.rrd"
HUB_DS = "in"
WEB_PORT = 26690
WEB_NAME = "rusthub19"
COMPARE_INTERVAL = 10
# The prefixes of the hub's own methods, whose cases run with the hub as the node.
HUB_METHODS = "inventory.,metricStore.,metrics.,node.,rrd."
# The hub's cases that deviate, each with its reason in the architecture overview.
HUB_DEVIATIONS = [
    "metrics.getStores: the node as target",
    "node.getFeatures: the node as target",
    "node.streamDbChanges: from 0-0",
    "node.streamDbChanges: after a position",
    "node.streamDbChanges: from +, the last entry",
    "node.streamDbChanges: from -",
    "node.streamDbChanges: without a position",
    "node.getDbStream: as Icinga Web 2 asks, without a position",
    "node.getDbStream: before +",
    "node.getDbStream: at the first position, only that entry",
]
# The edge node's cases a run skips, since the bench sets no variable for them: no simulated
# device has a table that takes the answer of snmp.scenario past the bound of an answer.
EDGE_SKIPS = [
    "snmp.scenario: a table past the bound of an answer",
]
WEB_ERRORS = ('class="autofocus error-message"', "gipfl-widget-hint error", "Fatal error",
              "Uncaught", "Warning: ", "Notice: ", "Deprecated: ")
# The links of the module's fixed paths, which `icingaweb2.sh serve` replaces.
LINKS = ("/run/imedge/node.sock", "/run/mysqld/mysqld.sock")


def module(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


def hexuuid(text):
    return "UNHEX('" + text.replace("-", "") + "')"


def build(args):
    """The three programs, built where no path is given, in CARGO_TARGET_DIR where it is set."""
    target = os.environ.get("CARGO_TARGET_DIR", os.path.join(REPO, "target"))
    target = os.path.join(REPO, target) if not os.path.isabs(target) else target
    for given, package, features, binary in (
            ("binary", "imedge-node", [], "imedge"),
            ("hub_binary", "imedge-hub", ["--features", "mysql"], "imedge-hub"),
            ("contract_binary", "imedge-contract-tests", [], "imedge-contract")):
        if getattr(args, given) is None:
            subprocess.run(["cargo", "build", "-q", "-p", package, *features], cwd=REPO,
                           check=True)
            setattr(args, given, os.path.join(target, "debug", binary))


def database_rows():
    """The rows Icinga Web 2 writes for the edge node, its credential, and its two targets."""
    agents = []
    for agent, address, label in ((DEVICE, DEVICE_ADDRESS, "device"),
                                  (SILENT, SILENT_ADDRESS, "silent")):
        host, port = address.rsplit(":", 1)
        agents.append(f"({hexuuid(agent)}, {hexuuid(CREDENTIAL)}, {hexuuid(EDGE)}, "
                      f"UNHEX('{BUSINESS}'), UNHEX('{PRODUCTION}'), INET6_ATON('{host}'), "
                      f"'ipv4', {port}, '{label}')")
    return (
        "INSERT INTO datanode (uuid, label, db_stream_position) VALUES "
        f"({hexuuid(EDGE)}, '{EDGE_NAME}', '0-0');"
        "INSERT INTO snmp_credential (credential_uuid, credential_name, snmp_version, "
        "security_name, security_level) VALUES "
        f"({hexuuid(CREDENTIAL)}, 'public', '2c', 'public', 'noAuthNoPriv');"
        "INSERT INTO snmp_agent (agent_uuid, credential_uuid, datanode_uuid, lifecycle_uuid, "
        "environment_uuid, ip_address, ip_protocol, snmp_port, label) VALUES "
        + ", ".join(agents) + ";"
        f"INSERT INTO snmp_target_health (uuid, state) VALUES ({hexuuid(SILENT)}, 'failing');")


def hub_file(store):
    """The RRD file `HUB_FILE` of the hub's own metric store, a value each minute of the last
    hour."""
    path = os.path.join(store, "rrdcached", "data", HUB_FILE)
    os.makedirs(os.path.dirname(path))
    start = (int(time.time()) - 3600) // 60 * 60
    subprocess.run(["rrdtool", "create", path, "--start", str(start - 60), "--step", "60",
                    f"DS:{HUB_DS}:GAUGE:120:U:U", "RRA:AVERAGE:0.5:1:1440"], check=True)
    subprocess.run(["rrdtool", "update", path,
                    *(f"{start + m * 60}:{m % 7}" for m in range(60))], check=True)


def free_address():
    with socketlib.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return f"127.0.0.1:{probe.getsockname()[1]}"


def write_configs(work, db_socket):
    """The configurations of the hub and of the edge node; returns their paths and the hub's
    socket."""
    state = os.path.join(work, "hub-state")
    pki = os.path.join(work, "hub-pki")
    baseline.hub_pki(pki, [EDGE], state)
    address = free_address()
    socket = os.path.join(work, "hub.sock")
    hub_store = os.path.join(work, "hub-metrics")
    hub_file(hub_store)
    hub = os.path.join(work, "hub.toml")
    with open(hub, "w", encoding="utf-8") as handle:
        handle.write(f'[node]\nuuid = "{baseline.HUB_UUID}"\nname = "rust-hub"\nrole = "hub"\n'
                     f'[hub]\nstate_directory = "{state}"\n'
                     f'admin_socket = "{os.path.join(work, "hub-admin.sock")}"\n'
                     f'socket = "{socket}"\n[hub-link]\nlisten = "{address}"\n'
                     f'[store]\nbackend = "mysql"\n[store.mysql]\nsocket = "{db_socket}"\n'
                     f'database = "imedge"\nuser = "{getpass.getuser()}"\n'
                     f'compare_interval = {COMPARE_INTERVAL}\n'
                     f'[icinga]\nmetric_store = "{hub_store}"\nstore_uuid = "{HUB_STORE}"\n')
    edge_dir = os.path.join(work, "edge")
    os.makedirs(edge_dir)
    edge = os.path.join(edge_dir, "node.toml")
    nodes = os.path.join(pki, "nodes")
    with open(edge, "w", encoding="utf-8") as handle:
        handle.write(f'[node]\nuuid = "{EDGE}"\nname = "{EDGE_NAME}"\nrole = "edge"\n'
                     f'socket = "{os.path.join(edge_dir, "node.sock")}"\n'
                     f'state = "{os.path.join(edge_dir, "state.redb")}"\n'
                     f'[hub-link]\naddress = "{address}"\nuuid = "{baseline.HUB_UUID}"\n'
                     f'ca = "{os.path.join(pki, "ca.pem")}"\n'
                     f'certificate = "{os.path.join(nodes, EDGE + ".pem")}"\n'
                     f'key = "{os.path.join(nodes, EDGE + ".key")}"\n'
                     '[snmp]\nallowed-networks = ["127.0.0.0/8"]\n'
                     f'[metric-stores."{os.path.join(edge_dir, "metrics")}"]\nname = "snmp"\n'
                     f'uuid = "{EDGE_STORE}"\n')
    return hub, edge, socket


def ask(socket, method, params=None, target=None, timeout=60):
    """One request of the compat RPC on `socket`, framed as a netstring; the whole answer."""
    request = {"jsonrpc": "2.0", "id": 1, "method": method}
    if params is not None:
        request["params"] = params
    if target is not None:
        request["target"] = target
    payload = json.dumps(request).encode()
    with socketlib.socket(socketlib.AF_UNIX) as client:
        client.settimeout(timeout)
        client.connect(socket)
        client.sendall(b"%d:%s," % (len(payload), payload))
        data = b""
        while True:
            length, colon, rest = data.partition(b":")
            if colon and len(rest) > int(length):
                return json.loads(rest[:int(length)])
            chunk = client.recv(65536)
            if not chunk:
                raise OSError("the socket closed before the answer")
            data += chunk


def edge_answers(socket, edge):
    """Whether the hub passes a call on to the edge node, and the node polled its device."""
    baseline.alive(edge, "the edge node")
    try:
        name = ask(socket, "node.getName", target=EDGE)
        health = ask(socket, "snmp.getKnownTargetsHealth", [], target=EDGE)
    except OSError:
        return False
    return name.get("result") == EDGE_NAME and health.get("result", {}).get(DEVICE) == "reachable"


def first_position(socket):
    """The first entry the hub shows of the edge node's change stream."""
    shown = ask(socket, "node.getDbStream", [], target=EDGE).get("result") or {}
    keys = sorted(shown, key=lambda key: tuple(int(p) for p in key.split("-")))
    return keys[0] if keys else None


def contract(args, socket, variables, methods=None, targeted=False):
    """Runs the suite with `variables` against `socket`; each case with its outcome."""
    command = [args.contract_binary, "run", "--socket", socket]
    for name, value in variables.items():
        command += ["--var", f"{name}={value}"]
    if methods:
        command += ["--methods", methods]
    if targeted:
        command.append("--targeted")
    result = subprocess.run(command, capture_output=True, text=True, check=False, cwd=REPO)
    outcomes, current = {}, None
    for line in result.stdout.splitlines():
        match = re.match(r"^(ok|FAIL|deviates|skip)\s+(.*)$", line)
        if match:
            current = match.group(2)
            outcomes[current] = {"outcome": match.group(1), "failures": []}
        elif current is not None and line.startswith(" "):
            outcomes[current]["failures"].append(line.strip())
    if not outcomes:
        raise RuntimeError(f"imedge-contract ran no case: {result.stderr.strip()}")
    return outcomes


def run_suite(args, socket, edge_store):
    """The suite against the hub's socket: for the edge node through the hub link, then for the
    hub itself; whether each holds as the ticket expects."""
    with open("/proc/sys/kernel/hostname", encoding="ascii") as handle:
        host = handle.read().strip()
    rust_node = module("rust_node", "rust-node.py")
    file, ds = rust_node.rrd_file(edge_store)
    position = first_position(socket)
    edge_vars = {"node": EDGE, "name": EDGE_NAME, "fqdn": host, "file": file, "ds": ds,
                 "device": DEVICE, "silent": SILENT, "credential": CREDENTIAL,
                 "deviceAddress": DEVICE_ADDRESS, "position": position or ""}
    edge = contract(args, socket, edge_vars, targeted=True)
    # The device too, which a case of the hub's deviations names, so that it fails as it deviates
    # rather than skips.
    hub_vars = {"node": baseline.HUB_UUID, "name": "rust-hub", "fqdn": host, "file": HUB_FILE,
                "ds": HUB_DS, "device": DEVICE, "silent": SILENT, "position": "0-0"}
    hub = contract(args, socket, hub_vars, methods=HUB_METHODS)
    for side, outcomes in (("edge node", edge), ("hub", hub)):
        for case, outcome in outcomes.items():
            print(f"{side}: {outcome['outcome']:8} {case}", flush=True)
            for failure in outcome["failures"]:
                print(f"    {failure}", flush=True)
    edge_failed = [c for c, o in edge.items() if o["outcome"] not in ("ok", "skip")]
    hub_failed = [c for c, o in hub.items() if o["outcome"] not in ("ok", "skip")]
    edge_skipped = [c for c, o in edge.items() if o["outcome"] == "skip"]
    hub_skipped = [c for c, o in hub.items() if o["outcome"] == "skip"]
    unexpected = [f"edge node: {c}" for c in edge_skipped if c not in EDGE_SKIPS]
    unexpected += [f"edge node, not skipped: {c}" for c in EDGE_SKIPS if c not in edge_skipped]
    unexpected += [f"hub: {c}" for c in hub_skipped]
    for case in unexpected:
        print(f"AN UNEXPECTED SKIP: {case}", flush=True)
    held = (position is not None and not edge_failed and hub_failed == HUB_DEVIATIONS
            and edge_skipped == EDGE_SKIPS and not hub_skipped)
    print(f"the suite: {len(edge)} cases for the edge node, {len(edge_failed)} failed, "
          f"{len(edge_skipped)} skipped; {len(hub)} for the hub, {len(hub_failed)} failed, "
          f"{len(hub_skipped)} skipped; "
          f"{'the deviations alone' if hub_failed == HUB_DEVIATIONS else 'NOT THE DEVIATIONS'}, "
          f"{'the expected skips alone' if not unexpected else 'NOT THE EXPECTED SKIPS'}",
          flush=True)
    return {"edge": edge, "hub": hub, "position": position}, held


class Form(html.parser.HTMLParser):
    """The fields of the forms of a page: each form's inputs, selected options, and buttons."""

    def __init__(self):
        super().__init__()
        self.forms, self.select = [], None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "form":
            self.forms.append({"action": attrs.get("action", ""), "fields": {}, "buttons": {}})
        elif not self.forms:
            return
        elif tag == "input" and attrs.get("name"):
            if attrs.get("type") == "submit":
                self.forms[-1]["buttons"][attrs["name"]] = attrs.get("value", "")
            elif attrs.get("type") not in ("checkbox", "radio") or "checked" in attrs:
                self.forms[-1]["fields"][attrs["name"]] = attrs.get("value", "")
        elif tag == "button" and attrs.get("name"):
            self.forms[-1]["buttons"][attrs["name"]] = attrs.get("value", "")
        elif tag == "select":
            self.select = attrs.get("name")
            self.forms[-1]["fields"].setdefault(self.select, "")
        elif tag == "option" and self.select and "selected" in attrs:
            self.forms[-1]["fields"][self.select] = attrs.get("value", "")

    def handle_endtag(self, tag):
        if tag == "select":
            self.select = None


class Web:
    """Icinga Web 2 over HTTP, each page kept in the working directory."""

    def __init__(self, work):
        self.work = work
        self.base = f"http://127.0.0.1:{WEB_PORT}/"
        self.count = 0
        # The form's token of CSRF belongs to the session of its cookie.
        self.opener = urllib.request.build_opener(
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

    def page(self, path, data=None):
        request = urllib.request.Request(
            self.base + path, data=urllib.parse.urlencode(data).encode() if data else None)
        try:
            with self.opener.open(request, timeout=60) as answer:
                status, body = answer.status, answer.read()
                kind = answer.headers.get("Content-Type", "")
        except urllib.error.HTTPError as error:
            status, body, kind = error.code, error.read(), error.headers.get("Content-Type", "")
        except OSError:
            return None, "", ""
        self.count += 1
        name = re.sub(r"[^a-z0-9]+", "_", path.lower())[:60]
        suffix = ".html" if "html" in kind or not kind else "." + kind.split("/")[-1][:8]
        with open(os.path.join(self.work, f"web-{self.count:02}-{name}{suffix}"), "wb") as out:
            out.write(body)
        if "html" in kind or "json" in kind or not kind:
            return status, body.decode("utf-8", "replace"), kind
        return status, body, kind

    def view(self, path, texts=()):
        status, body, _ = self.page(path)
        shown = {"status": status, "missing": [t for t in texts if t not in body],
                 "errors": [e for e in WEB_ERRORS if e in body]}
        print(f"Icinga Web 2, {path}: {shown}", flush=True)
        return shown, status == 200 and not shown["missing"] and not shown["errors"]

    def submit(self, path, values, button=None, index=-1):
        """Fills the form `index` of the page `path` with `values` and posts it with `button`,
        the first of its buttons where none is named."""
        status, body, _ = self.page(path)
        parser = Form()
        parser.feed(body)
        if status != 200 or not parser.forms:
            return status, body
        form = parser.forms[index]
        fields = {**form["fields"], **values}
        name = button or next(iter(form["buttons"]), None)
        if name is not None:
            fields[name] = form["buttons"].get(name, "")
        action = form["action"] or path
        action = action.lstrip("/")
        return self.page(action if not action.startswith("http") else path, fields)[:2]


def agent_uuid(db, address):
    host, port = address.rsplit(":", 1)
    found = db.sql(f"SELECT LOWER(HEX(agent_uuid)) FROM snmp_agent WHERE ip_address = "
                   f"INET6_ATON('{host}') AND snmp_port = {port}", "imedge")
    if not found:
        return None
    text = found[0][0]
    return f"{text[:8]}-{text[8:12]}-{text[12:16]}-{text[16:20]}-{text[20:]}"


def assignments(edge_log):
    """The counts of targets of the assignments the edge node applied, in order, each with when
    its line was read."""
    with open(edge_log, encoding="utf-8", errors="replace") as handle:
        return re.findall(r"applied the assignment of generation \d+ of the hub \S+: (\d+) targets",
                          handle.read())


def until_applied(edge_log, targets, bound):
    """Waits at most `bound` seconds until the edge node applies an assignment of `targets`
    targets after those it applied so far; returns the seconds it took, or None."""
    before = len(assignments(edge_log))
    start = time.monotonic()
    while time.monotonic() - start < bound:
        found = assignments(edge_log)[before:]
        if str(targets) in found:
            return round(time.monotonic() - start, 2)
        time.sleep(0.05)
    return None


def delete_through_the_form(web, uuid):
    """Deletes the target `uuid` through the module's form and its confirmation."""
    path = f"imedge/snmp/device?uuid={uuid}&action=modify"
    status, body, _ = web.page(path)
    parser = Form()
    parser.feed(body)
    buttons = [b for f in parser.forms for b, v in f["buttons"].items() if "elete" in v or
               "elete" in b]
    if status != 200 or not buttons:
        return f"no delete button on {path}: {status}"
    form = next(f for f in parser.forms if buttons[0] in f["buttons"])
    fields = {**form["fields"], buttons[0]: form["buttons"][buttons[0]]}
    status, body, _ = web.page(path, fields)
    parser = Form()
    parser.feed(body)
    confirm = [(f, b) for f in parser.forms for b, v in f["buttons"].items()
               if "really want to delete" in v]
    if not confirm:
        return f"no confirmation after the delete button: {status}"
    form, button = confirm[0]
    fields = {**form["fields"], button: form["buttons"][button]}
    status, _, _ = web.page(path, fields)
    return status


def graph_of_the_edge(web, db):
    """A graph of an interface's traffic of the edge node's device, as the module's views ask it:
    the file of the hub's database, drawn by the edge node's metric store through the hub."""
    found = db.sql("SELECT LOWER(HEX(uuid)) FROM rrd_file WHERE device_uuid = "
                   f"{hexuuid(DEVICE)} AND measurement_name = 'if_traffic' LIMIT 1", "imedge")
    if not found:
        return {"error": "no if_traffic file of the device in the hub's database"}, False
    text = found[0][0]
    uuid = f"{text[:8]}-{text[8:12]}-{text[12:16]}-{text[16:20]}-{text[20:]}"
    now = int(time.time())
    status, body, kind = web.page(f"imedge/graph?uuid={uuid}&template=if_traffic&width=400"
                                  f"&height=120&start={now - 3600}&end={now}")
    shown = {"file": uuid, "status": status, "type": kind, "bytes": len(body)}
    print(f"Icinga Web 2, a graph of the edge node's file {uuid}: {shown}", flush=True)
    return shown, status == 200 and kind.startswith("image/") and len(body) > 100


def discovery(web_dir, db, edge_log, socket):
    """The module's discovery command with a rule of the three responders; returns what it did
    and the targets it stored."""
    # The module's form of a rule keeps the seed as a list of lines, which its command passes on
    # and both nodes refuse ("Seed must be a string"); the rule holds it as one string here.
    settings = json.dumps({"seed": "127.203.0.1-3"})
    db.sql("INSERT INTO snmp_discovery_rule (uuid, credential_uuid, label, implementation, "
           f"settings) VALUES ({hexuuid(RULE)}, {hexuuid(CREDENTIAL)}, 'responders', "
           "'Icinga\\\\Module\\\\Imedge\\\\Discovery\\\\SeedFileNediStyle', "
           f"'{settings}')", "imedge")
    env = dict(os.environ, ICINGAWEB_CONFIGDIR=os.path.join(web_dir, f"etc-{WEB_NAME}"),
               ICINGAWEB_STORAGEDIR=os.path.join(web_dir, f"storage-{WEB_NAME}"),
               ICINGAWEB_LIBDIR=os.path.join(web_dir, "lib", "icinga-php"))
    before = len(assignments(edge_log))
    start = time.monotonic()
    out = os.path.join(os.path.dirname(edge_log), "discovery-command.log")
    with open(out, "wb") as log:
        command = subprocess.Popen(
            ["php", "-d", f"auto_prepend_file={os.path.join(web_dir, 'stop-loop.php')}",
             os.path.join(web_dir, "icingaweb2", "bin", "icingacli"), "imedge",
             "discovery", "run", "--rule", "responders", "--node", EDGE_NAME, "--auto-inventory",
             "--lifecycle", "Business as usual", "--verbose"],
            stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=env)
        # The command deletes its job at its end, in a function of PHP's shutdown. ReactPHP's
        # event loop would run before that until the connections to the node close, which they
        # never do, as `bench/icingaweb2.sh` tells of the web server; the file it prepends to a
        # request stops the loop first, so the command deletes its job, but its process still
        # does not end. Its work is done once the job it started is gone again, and it is
        # stopped then.
        seen, ended, applied = False, None, None
        while time.monotonic() - start < 120 and command.poll() is None:
            if applied is None and "5" in assignments(edge_log)[before:]:
                applied = round(time.monotonic() - start, 2)
            jobs = ask(socket, "snmp.getDiscoveryJobs", [], target=EDGE).get("result") or {}
            seen = seen or bool(jobs)
            if seen and not jobs:
                ended = "its job is gone"
                break
            time.sleep(0.2)
        if command.poll() is None:
            time.sleep(2)
            command.terminate()
            command.wait(10)
        else:
            ended = f"ended with {command.returncode}"
    stored = [agent_uuid(db, f"127.203.0.{i}:161") for i in (1, 2, 3)]
    while applied is None and time.monotonic() - start < 150:
        if "5" in assignments(edge_log)[before:]:
            applied = round(time.monotonic() - start, 2)
            break
        time.sleep(0.1)
    with open(out, encoding="utf-8", errors="replace") as log:
        output = log.read()[-2000:]
    shown = {"command": ended, "output": output, "stored": stored, "applied after": applied}
    print(f"the discovery command: {shown}", flush=True)
    done = ended in ("its job is gone", "ended with 0")
    return shown, done and all(stored) and applied is not None


def drive_icinga_web(bench, work, db, socket):
    """Criteria 6 and 7: the views, a target stored and deleted through the form, a graph of the
    edge node, and the discovery command; returns each step and whether all held."""
    web_dir = os.path.join(REPO, ".scratch", "icingaweb2")
    if not os.path.exists(os.path.join(web_dir, "stop-loop.php")):
        sys.exit(f"Icinga Web 2 is not installed: bash bench/icingaweb2.sh install {web_dir}")
    shutil.rmtree(os.path.join(web_dir, f"etc-{WEB_NAME}"), ignore_errors=True)
    bench.processes.start(
        ["bash", os.path.join(REPO, "bench", "icingaweb2.sh"), "serve", web_dir, WEB_NAME,
         str(WEB_PORT), socket, db.db_socket],
        os.path.join(work, "icingaweb2.log"), env=dict(os.environ, IMEDGE_DATABASE="imedge"))
    web = Web(work)
    baseline.wait_for(lambda: web.page("authentication/login")[0] is not None, 60,
                      "Icinga Web 2")
    edge_log = os.path.join(work, "edge.log")
    report, held = {}, True
    for path, texts in (("imedge/nodes", [EDGE_NAME]),
                        (f"imedge/snmp/device?uuid={DEVICE}",
                         ["sample-switch", "reachable and currently being polled by"])):
        report[path], ok = web.view(path, texts)
        held = held and ok
    # A target stored through the form.
    host, port = FORM_ADDRESS.rsplit(":", 1)
    before = len(assignments(edge_log))
    status, body = web.submit("imedge/snmp/device", {
        "ip_address": host, "snmp_port": port, "credential_uuid": CREDENTIAL,
        "datanode_uuid": EDGE, "lifecycle_uuid": "d71539b6-50f2-5ccf-804f-2980b8d8217b",
        "environment_uuid": "b8ac9370-7916-500d-8d5f-49a769f51ad4", "label": "form target"})
    answered = time.monotonic()
    stored = agent_uuid(db, FORM_ADDRESS)
    applied = None
    while time.monotonic() - answered < 5:
        if "3" in assignments(edge_log)[before:]:
            applied = round(time.monotonic() - answered, 2)
            break
        time.sleep(0.05)
    errors = [e for e in WEB_ERRORS if e in (body if isinstance(body, str) else "")]
    report["form store"] = {"status": status, "stored": stored, "errors": errors,
                            "applied within 5 s after the answer": applied}
    print(f"Icinga Web 2, the form stores {FORM_ADDRESS}: {report['form store']}", flush=True)
    held = held and stored is not None and applied is not None and not errors
    report["graph"], ok = graph_of_the_edge(web, db)
    held = held and ok
    if stored is not None:
        deleted = delete_through_the_form(web, stored)
        dropped = until_applied(edge_log, 2, COMPARE_INTERVAL + 10)
        report["form delete"] = {"status": deleted, "gone": agent_uuid(db, FORM_ADDRESS) is None,
                                 "dropped after": dropped}
        print(f"Icinga Web 2, the form deletes {FORM_ADDRESS}: {report['form delete']}",
              flush=True)
        held = held and report["form delete"]["gone"] and dropped is not None
    report["discovery"], ok = discovery(web_dir, db, edge_log, socket)
    held = held and ok
    found = report["discovery"]["stored"][0]
    if found:
        deleted = delete_through_the_form(web, found)
        dropped = until_applied(edge_log, 4, COMPARE_INTERVAL + 10)
        report["discovered delete"] = {"status": deleted,
                                       "gone": agent_uuid(db, "127.203.0.1:161") is None,
                                       "dropped after": dropped}
        print(f"Icinga Web 2, the form deletes 127.203.0.1:161: {report['discovered delete']}",
              flush=True)
        held = held and report["discovered delete"]["gone"] and dropped is not None
    return report, held


def links():
    return {link: os.readlink(link) if os.path.islink(link) else None for link in LINKS}


def put_back(found):
    for link, target in found.items():
        if target is not None:
            subprocess.run(["sudo", "-n", "ln", "-sfn", target, link], check=False)
        else:
            subprocess.run(["sudo", "-n", "rm", "-f", link], check=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--workdir", default="/var/tmp/imedge-rust-hub")
    parser.add_argument("--binary", help="the edge's program imedge")
    parser.add_argument("--hub-binary", help="an imedge-hub built with the Cargo feature mysql")
    parser.add_argument("--contract-binary", help="the program imedge-contract")
    parser.add_argument("--web", action="store_true", help="drive Icinga Web 2 on the hub")
    parser.add_argument("--suite", choices=("run", "skip"), default="run",
                        help="skip: leave the contract suite out, for a run of the web alone")
    parser.add_argument("--keep", action="store_true",
                        help="keep everything running at the end until Ctrl-C or SIGTERM")
    args = parser.parse_args()
    build(args)
    work = args.workdir
    if os.path.exists(work):
        if not os.path.exists(os.path.join(work, baseline.MARKER)):
            sys.exit(f"{work} exists and is not a working directory of the harness")
        shutil.rmtree(work)
    os.makedirs(work)
    open(os.path.join(work, baseline.MARKER), "w", encoding="ascii").close()
    found_links = links()
    bench = baseline.Bench(argparse.Namespace(walk=None, simulators=1), work)
    db = baseline.HubBench(argparse.Namespace(hub_nodes=0, hub_log_bin=False), work)
    db.processes = bench.processes
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    report, held = {}, False
    try:
        data = os.path.join(work, "sim", "data")
        os.makedirs(data)
        baseline.sampledata.write(os.path.join(data, "public.snmprec"), clock=False)
        bench.start_simulator("device", [DEVICE_ADDRESS, FORM_ADDRESS])
        module("php_node", "php-node.py").start_responders(bench)
        db.start_mariadb()
        db.sql(database_rows(), "imedge")
        hub_config, edge_config, socket = write_configs(work, db.db_socket)
        hub = bench.processes.start([args.hub_binary, "run", "--config", hub_config],
                                    os.path.join(work, "hub.log"))
        baseline.wait_for(lambda: baseline.alive(hub, "the hub") and os.path.exists(socket), 60,
                          "the hub's local socket")
        edge = bench.processes.start([args.binary, "run", "--config", edge_config],
                                     os.path.join(work, "edge.log"))
        baseline.wait_for(lambda: edge_answers(socket, edge), 120,
                          "the edge node through the hub's socket")
        edge_store = os.path.join(work, "edge", "metrics")
        rust_node = module("rust_node", "rust-node.py")
        baseline.log("waiting for the RRD files of the device")
        baseline.wait_for(lambda: rust_node.rrd_file(edge_store)[0] is not None, 600,
                          "an RRD file of the device")
        # A few updates, so that the file holds values the suite reads.
        time.sleep(90)
        held = True
        if args.suite == "run":
            report["suite"], held = run_suite(args, socket, edge_store)
        if args.web:
            report["icinga web 2"], shown = drive_icinga_web(bench, work, db, socket)
            held = held and shown
        report["held"] = held
        with open(os.path.join(work, "report.json"), "w", encoding="utf-8") as out:
            json.dump(report, out, indent=1, ensure_ascii=False)
        print(f"report: {os.path.join(work, 'report.json')}; "
              f"{'every step holds' if held else 'A STEP FAILED'}", flush=True)
        if args.keep:
            print(f"keeps running: the hub's socket {socket}, the database {db.db_socket}",
                  flush=True)
            signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
            while True:
                time.sleep(3600)
    except KeyboardInterrupt:
        pass
    finally:
        bench.processes.stop_all()
        baseline.reap(work, grace=10)
        put_back(found_links)
        print(f"the links {', '.join(LINKS)} are put back", flush=True)
    sys.exit(0 if held else 1)


if __name__ == "__main__":
    main()
