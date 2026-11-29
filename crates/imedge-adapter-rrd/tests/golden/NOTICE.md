# RRD files of the PHP node

Mirrors im-edge/metrics-feature@46e7280: `php.fetch.json` holds a fixed
sequence of measurements and, for each RRD file the PHP node's metric store wrote from it, the data
sources and RRAs of `rrdtool info` and the rows of `rrdtool fetch`, captured by
`bench/rrd_golden.py` with the commits the file names. No upstream file is copied.

The repositories of im-edge these files rest on are under the MIT License; their copyright notice
and licence text stand in [`THIRD-PARTY-NOTICES.md`](../../../../THIRD-PARTY-NOTICES.md).
