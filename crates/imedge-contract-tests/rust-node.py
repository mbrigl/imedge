"""Starts a Rust node in the contract fixture and keeps it running.

    python3 crates/imedge-contract-tests/rust-node.py [--workdir DIR] [--binary PATH]

The counterpart of `php-node.py` for the methods the Rust node offers so far: `metrics.*`,
`rrd.*`, `metricStore.*`, and those of `node.*` but the change stream's. The node polls the device `DEVICE` at 127.0.0.1:26101, which
snmpsim answers with the sample data of `bench/sampledata.py`, through its section [bench], so
a build with the Cargo feature `bench` runs it; without --binary the script builds one. Its
metric store `snmp` holds the RRD files of the device. When an RRD file holds a few updates, the
script prints the socket, the fixture variables, and the method prefixes as arguments of
`cargo run -p imedge-contract-tests --bin imedge-contract -- run`, and waits for Ctrl-C or
SIGTERM.

Its ports and working directory differ from those of `php-node.py` and of the baseline
benchmark, so all may run at once.
"""

import argparse
import glob
import os
import shutil
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench"))

import baseline  # noqa: E402

NODE = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f41"
STORE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e0b"
DEVICE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e02"
SILENT = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e03"
CREDENTIAL = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e01"
DEVICE_ADDRESS = "127.0.0.1:26101"
METHODS = ",".join([
    "metrics.", "rrd.", "metricStore.", "node.getIdentifier", "node.getName",
    "node.getAvailableMethods", "node.getFeatures", "node.getConnections", "node.getSettings",
    "node.listListeners",
])


def config(workdir, store):
    return f"""[node]
uuid = "{NODE}"
name = "contract-rust"
role = "edge"
socket = "{os.path.join(workdir, 'node.sock')}"

[metric-stores."{store}"]
name = "snmp"
uuid = "{STORE}"

[bench]
community = "public"
targets = ["{DEVICE_ADDRESS}"]
"""


def rrd_file(store):
    """An RRD file of the store and its first data source, as relative path and name."""
    data = os.path.join(store, "rrdcached", "data")
    for path in sorted(glob.glob(os.path.join(data, "**", "*.rrd"), recursive=True)):
        info = subprocess.run(["rrdtool", "info", path], capture_output=True, text=True,
                              check=False).stdout
        for line in info.splitlines():
            if line.startswith("ds[") and line.endswith("].index = 0"):
                return os.path.relpath(path, data), line[3:line.index("]")]
    return None, None


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--workdir", default="/var/tmp/imedge-contract-rust")
    parser.add_argument("--binary", help="an imedge built with the Cargo feature bench")
    args = parser.parse_args()
    binary = args.binary
    if binary is None:
        subprocess.run(["cargo", "build", "-q", "-p", "imedge-node", "--features", "bench"],
                       cwd=REPO, check=True)
        binary = os.path.join(REPO, "target", "debug", "imedge")
    if os.path.exists(args.workdir):
        if not os.path.exists(os.path.join(args.workdir, baseline.MARKER)):
            sys.exit(f"{args.workdir} exists and is not a working directory of the harness")
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    open(os.path.join(args.workdir, baseline.MARKER), "w", encoding="ascii").close()

    bench = baseline.Bench(argparse.Namespace(walk=None, simulators=1), args.workdir)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    try:
        data = os.path.join(args.workdir, "sim", "data")
        os.makedirs(data, exist_ok=True)
        baseline.sampledata.write(os.path.join(data, "public.snmprec"), clock=False)
        bench.start_simulator("device", [DEVICE_ADDRESS])
        store = os.path.join(args.workdir, "metrics")
        path = os.path.join(args.workdir, "node.toml")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(config(args.workdir, store))
        node = bench.processes.start([binary, "run", "--config", path],
                                     os.path.join(args.workdir, "node.log"))
        baseline.log("waiting for the RRD files of the device")
        found = {}

        def has_file():
            if not baseline.alive(node, "the Rust node"):
                return False
            found["file"], found["ds"] = rrd_file(store)
            return found["file"] is not None

        baseline.wait_for(has_file, 600, "an RRD file of the device")
        # A few updates, so that the file holds values the suite reads.
        time.sleep(90)
        socket = os.path.join(args.workdir, "node.sock")
        print(f"socket: {socket}")
        print(f"--socket {socket} --methods {METHODS} --var node={NODE} "
              f"--var credential={CREDENTIAL} --var device={DEVICE} --var silent={SILENT} "
              f"--var file={found['file']} --var ds={found['ds']} "
              f"--var deviceAddress={DEVICE_ADDRESS}", flush=True)
        while True:
            time.sleep(3600)
    except KeyboardInterrupt:
        pass
    finally:
        bench.processes.stop_all()
        baseline.reap(args.workdir, grace=10)


if __name__ == "__main__":
    main()
