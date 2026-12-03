# RRD files of the PHP metrics feature from the performance data spool

Mirrors im-edge/metrics-feature@46e7280: `php.spool.json` holds a fixed
set of spool files of Icinga 2 performance data and, for each RRD file the PHP metrics feature's
receiver `PerfDataSpool` wrote from them, the instance it holds, the subject the PHP hub gives its
host, its data sources with the labels of their values, the data sources and RRAs of
`rrdtool info`, and the rows of `rrdtool fetch`, captured by `bench/icinga_golden.py` with the
commits the file names. No upstream file is copied.

The repositories of im-edge these files rest on are under the MIT License; their copyright notice
and licence text stand in [`THIRD-PARTY-NOTICES.md`](../../../../THIRD-PARTY-NOTICES.md).
