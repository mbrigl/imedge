"""Writes the localized privacy keys of AES-192 and AES-256 in both key extensions, as pysnmp
derives them, to standard output: python -I aes-key-extension.py > aes-key-extension.json

pysnmp names the Cisco extension (draft-reeder-snmpv3-usm-3desede-00) Aes192 and Aes256, and the
extension of draft-blumenthal-aes-usm-04 AesBlumenthal192 and AesBlumenthal256. The password and
the engine ID are those of RFC 3414 A.3. Only MD5, SHA-1, and SHA-224 give keys shorter than 32
octets, so only they need an extension.
"""
import hashlib
import json

import pysnmp
import pysnmp.proto.secmod.rfc3414.service  # noqa: F401 -- breaks an import cycle of pysnmp
from pysnmp.proto import rfc1902
from pysnmp.proto.secmod.eso.priv import aes192, aes256
from pysnmp.proto.secmod.rfc3414 import localkey
from pysnmp.proto.secmod.rfc3414.auth import hmacmd5, hmacsha
from pysnmp.proto.secmod.rfc7860.auth import hmacsha2

PASSWORD = b"maplesyrup"
ENGINE_ID = bytes.fromhex("000000000000000000000002")
AUTH = [
    ("MD5", hmacmd5.HmacMd5.SERVICE_ID, hashlib.md5),
    ("SHA-1", hmacsha.HmacSha.SERVICE_ID, hashlib.sha1),
    ("SHA-224", hmacsha2.HmacSha2.SHA224_SERVICE_ID, hashlib.sha224),
]
PRIVACY = [
    ("AES-192C", aes192.Aes192),
    ("AES-256C", aes256.Aes256),
    ("AES-192", aes192.AesBlumenthal192),
    ("AES-256", aes256.AesBlumenthal256),
]

cases = []
for auth, service, digest in AUTH:
    master = localkey.hash_passphrase(PASSWORD, digest)
    for name, protocol in PRIVACY:
        key = protocol().localize_key(service, master, rfc1902.OctetString(ENGINE_ID))
        cases.append({"auth": auth, "privacy": name, "key": bytes(key).hex()})
print(json.dumps({
    "source": f"pysnmp {pysnmp.__version__}, an implementation independent of async-snmp: "
              "tests/vectors/aes-key-extension.py run by the Python of the snmpsim pipx environment",
    "password": PASSWORD.decode(),
    "engine_id": ENGINE_ID.hex(),
    "cases": cases,
}, indent=2))
