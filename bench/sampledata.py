"""Sample data for the simulator: a synthetic switch, written as an snmprec file of snmpsim.

No recorded walk of a real device exists yet. This module writes one from sample data instead,
and every scenario the benchmark measures with it is marked as simulated from sample data. A
recorded walk dropped into `bench/walks/` as `<name>.snmprec` takes its place.

The device answers every object identifier the polling scenarios of the PHP node read:
the system group and sysInfo extras, the interface tables, the bridge and STP tables, the
ENTITY-MIB and ENTITY-SENSOR-MIB rows. Counters grow by the `numeric` variation module of
snmpsim, and sysLocation carries the clock of the simulator (`bench/snmpsim/clock.py`).
"""

# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the object identifiers the scheduled scenarios read

# Eight ports keep the RRD files of a target at 28 (three per port, one per sensor): the PHP node
# creates its RRD files one at a time, and the ramp waits for them before it measures.
INTERFACES = 8
ENTITIES = 8
SENSORS = 4

# Marks the data as sample data in every report that uses it.
ORIGIN = "simulated from sample data"


def _oid_key(line):
    return tuple(int(part) for part in line.split("|", 1)[0].split("."))


def records(clock=True):
    """The records of the synthetic device as snmprec lines, sorted by object identifier."""
    out = []

    def add(oid, tag, value):
        out.append(f"{oid}|{tag}|{value}")

    def counter(oid, tag, rate):
        maximum = 18446744073709551615 if tag == 70 else 4294967295
        add(oid, f"{tag}:numeric", f"rate={rate},wrap=1,max={maximum}")

    system = "1.3.6.1.2.1.1"
    add(f"{system}.1.0", 4, "IMEdge benchmark sample switch, synthetic data")
    add(f"{system}.2.0", 6, "1.3.6.1.4.1.8072.3.2.10")
    add(f"{system}.3.0", "67:numeric", "rate=100")
    add(f"{system}.4.0", 4, "bench@example.invalid")
    add(f"{system}.5.0", 4, "sample-switch")
    if clock:
        add(f"{system}.6.0", "4:clock", "")
    else:
        add(f"{system}.6.0", 4, "bench rack")
    add(f"{system}.7.0", 2, 6)
    # SNMP-FRAMEWORK-MIB: engine ID, boots, time, max message size.
    add("1.3.6.1.6.3.10.2.1.1.0", "4x", "80001f8803525400123456")
    add("1.3.6.1.6.3.10.2.1.2.0", 2, 3)
    add("1.3.6.1.6.3.10.2.1.3.0", "2:numeric", "rate=1")
    add("1.3.6.1.6.3.10.2.1.4.0", 2, 1500)
    # HOST-RESOURCES-MIB hrSystemUptime, BRIDGE-MIB dot1dBaseBridgeAddress.
    add("1.3.6.1.2.1.25.1.1.0", "67:numeric", "rate=100")
    add("1.3.6.1.2.1.17.1.1.0", "4x", "525400123456")

    for i in range(1, INTERFACES + 1):
        mac = f"5254001234{i:02x}"
        iftable = "1.3.6.1.2.1.2.2.1"
        add(f"{iftable}.1.{i}", 2, i)
        add(f"{iftable}.2.{i}", 4, f"GigabitEthernet0/{i}")
        add(f"{iftable}.3.{i}", 2, 6)
        add(f"{iftable}.4.{i}", 2, 1500)
        add(f"{iftable}.5.{i}", 66, 1000000000)
        add(f"{iftable}.6.{i}", "4x", mac)
        add(f"{iftable}.7.{i}", 2, 1)
        add(f"{iftable}.8.{i}", 2, 1 if i % 4 else 2)
        counter(f"{iftable}.11.{i}", 65, 800 + i)
        counter(f"{iftable}.12.{i}", 65, 3)
        add(f"{iftable}.13.{i}", 65, 0)
        add(f"{iftable}.14.{i}", 65, 0)
        add(f"{iftable}.15.{i}", 65, 0)
        counter(f"{iftable}.17.{i}", 65, 700 + i)
        counter(f"{iftable}.18.{i}", 65, 2)
        add(f"{iftable}.19.{i}", 65, 0)
        add(f"{iftable}.20.{i}", 65, 0)
        ifxtable = "1.3.6.1.2.1.31.1.1.1"
        add(f"{ifxtable}.1.{i}", 4, f"Gi0/{i}")
        counter(f"{ifxtable}.6.{i}", 70, 100000 + i)
        counter(f"{ifxtable}.10.{i}", 70, 90000 + i)
        add(f"{ifxtable}.15.{i}", 66, 1000)
        add(f"{ifxtable}.16.{i}", 2, 2)
        add(f"{ifxtable}.17.{i}", 2, 1)
        add(f"{ifxtable}.18.{i}", 4, f"port {i}")
        stp = "1.3.6.1.2.1.17.2.15.1"
        add(f"{stp}.3.{i}", 2, 5)
        add(f"{stp}.5.{i}", 2, 4)
        add(f"{stp}.8.{i}", "4x", "8000525400123456")
        add(f"{stp}.9.{i}", "4x", f"80{i:02x}")

    entity = "1.3.6.1.2.1.47.1.1.1.1"
    for e in range(1, ENTITIES + 1):
        add(f"{entity}.2.{e}", 4, f"Sample entity {e}")
        add(f"{entity}.4.{e}", 2, 0 if e == 1 else 1)
        add(f"{entity}.5.{e}", 2, 3 if e == 1 else 10)
        add(f"{entity}.6.{e}", 2, -1)
        add(f"{entity}.7.{e}", 4, f"entity{e}")
        add(f"{entity}.8.{e}", 4, "1.0")
        add(f"{entity}.9.{e}", 4, "1.0")
        add(f"{entity}.10.{e}", 4, "1.0")
        add(f"{entity}.11.{e}", 4, f"SN{e:06d}")
        add(f"{entity}.12.{e}", 4, "Sample Vendor")
        add(f"{entity}.13.{e}", 4, "SAMPLE-1")
        add(f"{entity}.14.{e}", 4, "")
        add(f"{entity}.15.{e}", 4, "")
        add(f"{entity}.16.{e}", 2, 2)
    for e in range(2, ENTITIES + 1):
        add(f"1.3.6.1.2.1.47.1.3.2.1.2.{e}.0", 6, f"1.3.6.1.2.1.2.2.1.1.{e - 1}")
    sensor = "1.3.6.1.2.1.99.1.1.1"
    for s in range(1, SENSORS + 1):
        add(f"{sensor}.1.{s}", 2, 8)
        add(f"{sensor}.2.{s}", 2, 9)
        add(f"{sensor}.3.{s}", 2, 0)
        add(f"{sensor}.4.{s}", "2:numeric", "function=sin,rate=0.01,scale=5,offset=40")
        add(f"{sensor}.5.{s}", 2, 1)
        add(f"{sensor}.6.{s}", 2, 60)

    return sorted(out, key=_oid_key)


def write(path, clock=True):
    with open(path, "w", encoding="ascii") as handle:
        handle.write("\n".join(records(clock)) + "\n")
