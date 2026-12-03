# Performance data of Icinga 2 in the PHP metrics feature

How the PHP hub keeps the performance data of Icinga 2 in RRD files, described for a developer who
does not read PHP: how its receivers read the spool and the event stream, how it reads the
performance data, and how it names files and data sources. The Rust hub writes the same files
from the same performance data (ticket 10 of the hub, `crates/imedge-adapter-icinga`); the golden
files of `bench/icinga_golden.py` hold the PHP metrics feature to this description.

Analysed commit: metrics-feature 46e72805570fba3fac204d2de728b29a122b17a1, with the libraries its
lock file names, imedge/icinga-perf-data among them. The commit is that of
[`docs/reference/README.md`](../../docs/reference/README.md). This file restates the behaviour in
its own words.

Mirrors im-edge/metrics-feature@46e7280: the receivers of a metric store and the receiver
`PerfDataSpool` (`PerfDataShipper`), the unused `IcingaStreamer`, the reading of a spool line and
of performance data (`PerfDataFile`, `PerfDataParser`, `PerfDataStringList`,
`PerfDataStringParser` of imedge/icinga-perf-data), the hash `metrics:ci` and its file
configuration (`CiConfig`), and the subject of a host in `rrd_file.device_uuid`.

## Receivers

A metric store of the metrics feature lists its receivers in `.icinga-metrics/metric-store.json`
under `receivers`, each with a UUID, a `name`, `enabled`, an `implementation`, and `settings`. The
node starts the receivers of each store it finds at its start.

### The spool: `PerfDataSpool`

The setting `spool-directory` names the directory into which the perfdata writer of Icinga 2
rotates its files. The receiver:

1. lists the directory and takes every readable file, a link to one among them, whose name ends
   in a dot and digits (`/\.\d+$/`), such as `service-perfdata.1795287661`; a file of another name,
   such as the one the perfdata writer is still writing, stays;
2. sorts the names as strings and reads the files in that order, each whole into memory, a line at
   a time;
3. reads each line as below; a line that fails is logged at the level error as
   `Metrics error: <why>` and counted, and the file's other lines are written;
4. hands the measurements of the whole file to the store at once, and deletes the file;
5. lists the directory again; where it found no file, it waits five seconds first.

A file that holds no line it can read is deleted all the same; nothing is moved aside, and no
bound applies to the number of files, the length of a line, or the size of a file.

### The event stream: `IcingaStreamer`

`src/IcingaStreamer.php` would follow the event stream of the Icinga API, but no receiver,
command, or configuration creates it, and it names classes that neither the feature nor its
libraries define (`Loop`, `ConnectionInterface`, `PeerCertificate`, the client of
gipfl/icinga-api). The PHP hub at this commit therefore reads no event stream; the spool is its
only source of performance data. The Rust hub's receiver of the event stream has no PHP behaviour
to match beyond the files it writes, which are those of the spool receiver for the same check
results.

## A line of the spool

A line is fields apart by tabs, each `KEY::value`; a field without `::` is skipped, and a later
field of a key replaces an earlier one. `DATATYPE` decides the rest:

| `DATATYPE` | Required fields | Measured instance |
|------------|-----------------|-------------------|
| `HOSTPERFDATA` | `HOSTNAME`, `HOSTCHECKCOMMAND`, `HOSTPERFDATA` | the host, no service |
| `SERVICEPERFDATA` | `HOSTNAME`, `SERVICEDESC`, `SERVICECHECKCOMMAND`, `SERVICEPERFDATA` | the host and the service |

A line without `DATATYPE`, with another data type, or without a required field fails whole. The
time of the measurements is `TIMET`, seconds since the epoch, or now where the line has none. The
check command is the command field as it stands.

## The performance data

The performance data is labels with their values, apart by blanks:

- a label stands bare, in single quotes, or in double quotes, and ends at the `=`; a quoted label
  may hold blanks;
- the value is the text after `=` up to the next blank, of which the part before the first `;`
  counts; the warning and critical thresholds, the minimum, and the maximum after it are read and
  not stored;
- a label with nothing after its `=` is skipped, but the reader then skips the blanks after it,
  so that the next label is read as its value: `empty= ratio=4` fails the line, while `ratio=4
  empty=` at its end passes;
- a value is a number, `-?\d+(\.\d+)?([eE]\+?\d{1,3})?`, followed by a unit of letters, `%`, or `°`.
  A negative exponent, a value such as `U` for unknown, or any other form fails the whole line;
- the unit `c` makes the value a counter; every other unit, and none, a gauge;
- a label of the form `<instance>::<check command>::<label>`, as check_multi writes it, gives its
  value the instance and the check command of the label, and every label after it in the same
  performance data goes to that instance and check command too, also one without `::`.

## Files and data sources

The store keeps one RRD file per measured instance, named in the Redis hash `metrics:ci`. Its key
is the JSON array `[host, service or null, instance or null, {"check_command": ...}]`, so the same
check under another check command gets a file of its own. Its value names the file and its data
sources:

- `filename`: `<two hex digits>/<32 hex digits>.rrd` below the store's data directory, from a
  random UUID in hex whose first two digits name the directory;
- `dsNames`: the data sources of the file, in the order of the file;
- `dsMap`: for each label whose data source has another name, the label and that name.

A data source is named by its label, each character but a letter, a digit, or `_` replaced by `_`,
runs of `_` joined, and cut to 19 characters; a name taken already in the file gets `_2`, or the
next number, cut to fit: `/var/lib/very-long-path-a` and `/var/lib/very-long-path-b` give
`_var_lib_very_long_` and `_var_lib_very_lon_2`. A gauge is `GAUGE`, a counter `DERIVE` with a
minimum of 0, each with a heartbeat of 8640 seconds and no maximum. A file has a step of one second,
starts at the full hour before its first measurement, and holds fifteen RRAs: AVERAGE, MIN, and MAX
of 1 second for 2 hours, of 15 seconds for 2 days, of 5 minutes for 15 days, of 30 minutes for
100 days, and of 6 hours for 5 years. These are the files of the edge node's metric store
(`crates/imedge-adapter-rrd`, `layout.rs`).

The first measurement of a new instance creates its file and is not written into it; the next
one is. A measurement with a label the file has no data source for adds the data source to the
file.

## The subject of a host

The central schema gives each file a subject, `rrd_file.device_uuid`. For a file of Icinga
performance data it is the host's name where that name is a UUID, as ramsey/uuid reads one: the
hyphenated form, with or without `urn:`, `uuid:`, and braces. For any other host name it is the
UUID of version 5 of the name in the namespace `2e012390-58f9-4e84-8d15-ac61fec61ff1`. A host
named by a UUID is so named by an operator for whom the host is a target of the inventory; any
other host never had a target.

## Deviations of the Rust hub

The Rust hub writes the values the PHP hub writes into the same files, as the golden files show,
and deviates where the PHP metrics feature loses values or reads without bound:

- **A label whose data source has another name.** The PHP store's Lua script `prepareValueString`
  looks a value up by its data source's name, not by its label, so a label such as
  `Memory in Byte`, whose data source is `Memory_in_Byte`, is always written as unknown. The Rust
  hub writes its value. The golden files hold the PHP files' unknown values, and the parity test
  checks that the Rust files hold the values instead.
- **The first measurement of a new instance.** The Rust hub writes it into the file it creates.
- **A first measurement on the full hour.** A new file starts at the full hour strictly before
  its first measurement, so that a measurement whose time is a full hour is written; a file that
  started on that hour would refuse it as not newer. Only the start of such a new file differs.
- **A label the file has no data source for.** The Rust hub counts it as an unknown value and
  does not change the file.
- **The check command.** The Rust hub keys a file by host, service, and instance, and keeps the
  check command in its tags; a check whose command changes keeps its file.
- **Bounds.** The Rust receiver takes 10,000 files per scan, lines of up to 256 KiB, and 256
  values per measured instance and time; a file it cannot read, or of whose lines none is
  performance data, it moves into the directory `failed` of the spool, up to 1,000 files, and
  logs its name. A link is moved aside, not followed.
- **Performance data past a bound.** The PHP parser reads every label of a check result. The
  Rust receivers stop reading at the 4,097th label, or once the values would take more than
  4 MiB, and drop the whole check result, logging why; a measured instance of more than 256
  values is dropped as before. PHP would write a check result of more labels, adding a data
  source for each to its file.
- **The tenant of a file of a host named by a UUID that names no target.** PHP keeps no tenant.
  The Rust hub records none for such a file, so that no token reaches it, also when its
  receivers create the file: the hub cannot tell such a host from one whose target was deleted.
  Once a target of that UUID exists, the next write to the file records the target and its
  tenant. Only a file of a host whose name is no UUID goes to the default tenant. The
  maintainer's decision 15 of 2026-12-01 reads "the default tenant for a host that matches
  none"; this reading is stricter, and the maintainer accepts it or not at the pull request of
  `feat/hub`.
