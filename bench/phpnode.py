"""The PHP node under test: its control socket, its Redis, and the processes it runs.

The node takes JSON-RPC 2.0 requests framed as netstrings on its control socket. Its Redis keeps
the stream `snmp:result`, one entry per finished scenario execution with its duration. Both are
interfaces of the PHP node only; a Rust node gets a driver of its own beside this one.
"""

# LICENSE-PENDING(im-edge/node@65f829b): interface — the control socket's JSON-RPC over netstrings and the process layout of the node
# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the Redis stream snmp:result and the duration field of its entries

import json
import os
import socket


class RpcError(RuntimeError):
    pass


class ControlSocket:
    """A JSON-RPC client of the node's control socket, one request at a time."""

    def __init__(self, path, timeout=60.0):
        self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._sock.settimeout(timeout)
        self._sock.connect(path)
        self._buffer = b""
        self._next_id = 1

    def close(self):
        self._sock.close()

    def request(self, method, params=None):
        request_id = self._next_id
        self._next_id += 1
        message = {"jsonrpc": "2.0", "id": request_id, "method": method}
        if params is not None:
            message["params"] = params
        payload = json.dumps(message).encode()
        self._sock.sendall(b"%d:%s," % (len(payload), payload))
        while True:
            answer = json.loads(self._read_netstring())
            if answer.get("id") != request_id:
                # A notification of the node, such as a log line; not the answer.
                continue
            if "error" in answer:
                raise RpcError(f"{method}: {answer['error']}")
            return answer.get("result")

    def _read_netstring(self):
        while True:
            colon = self._buffer.find(b":")
            if colon > 0:
                length = int(self._buffer[:colon])
                end = colon + 1 + length
                if len(self._buffer) > end:
                    payload = self._buffer[colon + 1:end]
                    self._buffer = self._buffer[end + 1:]
                    return payload
            chunk = self._sock.recv(65536)
            if not chunk:
                raise RpcError("the control socket closed")
            self._buffer += chunk


class Redis:
    """A minimal RESP client of a Redis Unix socket, enough for XREAD and INFO."""

    def __init__(self, path, timeout=30.0):
        self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._sock.settimeout(timeout)
        self._sock.connect(path)
        self._file = self._sock.makefile("rb")

    def close(self):
        self._file.close()
        self._sock.close()

    def command(self, *args):
        parts = [b"*%d\r\n" % len(args)]
        for arg in args:
            data = arg if isinstance(arg, bytes) else str(arg).encode()
            parts.append(b"$%d\r\n%s\r\n" % (len(data), data))
        self._sock.sendall(b"".join(parts))
        return self._reply()

    def _reply(self):
        line = self._file.readline()
        if not line:
            raise RpcError("redis closed the connection")
        kind, rest = line[:1], line[1:-2]
        if kind == b"+":
            return rest.decode()
        if kind == b"-":
            raise RpcError(rest.decode())
        if kind == b":":
            return int(rest)
        if kind == b"$":
            length = int(rest)
            if length < 0:
                return None
            data = self._file.read(length + 2)[:-2]
            return data
        if kind == b"*":
            count = int(rest)
            if count < 0:
                return None
            return [self._reply() for _ in range(count)]
        raise RpcError(f"unexpected redis reply {line!r}")


def result_durations(entries):
    """The scenario executions of an XREAD answer on `snmp:result`.

    Yields (entry id, milliseconds since the epoch of the entry, scenario uuid, duration in
    seconds or None) per entry; the entry id carries the moment the node stored the result.
    """
    for entry_id, fields in entries:
        data = dict(zip(fields[0::2], fields[1::2]))
        response = json.loads(data.get(b"response", b"{}"))
        duration = response.get("duration")
        millis = int(entry_id.split(b"-")[0])
        scenario = data.get(b"scenario", b"").decode()
        yield entry_id, millis, scenario, (duration / 1e9 if duration else None)


def process_tree(root_pid):
    """The process ids of root_pid and all its descendants, read from /proc."""
    parents = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open(f"/proc/{name}/stat", encoding="ascii", errors="replace") as handle:
                stat = handle.read()
        except OSError:
            continue
        parents[int(name)] = int(stat[stat.rindex(")") + 2:].split()[1])
    return descendants(root_pid, parents)


def descendants(root_pid, parents):
    """root_pid and all its descendants, from a map of each process id to its parent's."""
    children = {}
    for pid, ppid in parents.items():
        children.setdefault(ppid, []).append(pid)
    tree, todo = [], [root_pid]
    while todo:
        pid = todo.pop()
        tree.append(pid)
        todo.extend(children.get(pid, []))
    return tree
