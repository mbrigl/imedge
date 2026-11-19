"""Variation module of snmpsim: answers with the wall clock of the simulator in milliseconds.

The benchmark serves it as sysLocation of its probe targets. The node stores sysLocation in the
central database, so the database holds the moment the device answered, and a trigger beside it
the moment the row changed: their difference is the end-to-end latency from the poll to the row.

snmpsim loads this file by its name, `clock`, from `--variation-modules-dir`, and a record
`<oid>|4:clock|` selects it.
"""

import time


def init(**context):
    pass


def variate(oid, tag, value, **context):
    if not context["nextFlag"] and not context["exactMatch"]:
        return context["origOid"], tag, context["errorStatus"]
    return oid, tag, str(int(time.time() * 1000))


def record(oid, tag, value, **context):
    raise NotImplementedError("the clock module only answers, it records nothing")


def shutdown(**context):
    pass
