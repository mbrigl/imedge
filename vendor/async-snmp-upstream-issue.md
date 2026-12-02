# Draft: upstream issue for lukeod/async-snmp

Not sent. The maintainer decides whether and how to file it. Title and body below are meant to be
pasted as they stand; the patch at the end applies to async-snmp 0.18.1 (`git apply -p1` in the
crate root, or the same hunks on main).

---

## Title

SNMPv3 DES/3DES: response dropped when the agent pads a full 8-octet block

## Body

### Summary

`decode_scoped_pdu` (`src/message/v3.rs`) accepts at most 7 octets after the decrypted scoped PDU
for DES and 3DES (`maximum_suffix = 7`). Agents that always pad the plaintext with
`8 - len % 8` octets append a whole 8-octet block when the scoped PDU is already a multiple of 8
octets long. async-snmp rejects such a response with a `TrailingData` decode error (8 unconsumed
bytes), and the request times out. AES (CFB) is not affected, since it does not pad.

Seen with 0.18.1; the limit appears unchanged in 0.19.1.

### Who pads that way

pysnmp (and therefore snmpsim), `pysnmp/proto/secmod/rfc3414/priv/des.py`, `encrypt_data`:

```python
dataToEncrypt + univ.OctetString((0,) * (8 - len(dataToEncrypt) % 8)).asOctets()
```

With `len % 8 == 0` this appends 8 zero octets. Observed with pysnmp 7.1.34.

### Why it is valid input

RFC 3414 section 8.1.1.2 only says the data "is padded at the end as necessary" and that "the
actual pad value is irrelevant". The scoped PDU is a BER TLV, so the receiver finds its end from
the encoded length and does not need to rely on the padding length. A whole block of padding is
wasteful but not malformed.

### How it shows

The failure depends on the length of the response's scoped PDU, so it looks random: a response
fails whenever `len(scopedPDU) % 8 == 0`. Example: an agent with a 21-octet engine ID, context
name `simulated-device` (16 octets), answering a get of sysDescr.0 with the 16-octet string
`Simulated device`, produces a scoped PDU of 85 octets plus the BER length of the request-id. With
a 3-octet request-id (0x8000..=0x7fffff) that is 88 octets, so every DES and 3DES response of that
request-id range is dropped, with every authentication protocol, while 1-, 2- and 4-octet
request-ids work. Because the request-id counter is seeded at random per process, about one
process in 256 hits that range, and with varied responses about one in eight DES/3DES responses
is lost.

### Reproduction

1. Start snmpsim (pysnmp 7.x with `cryptography`) with an SNMPv3 user using DES or 3DES privacy,
   engine ID `80004fb80570616464696e672d70696e6e65643136` (21 octets), and a data file in context
   `simulated-device` with `1.3.6.1.2.1.1.1.0|4|Simulated device`.
2. In the client process, advance `async_snmp::transport::alloc_request_id()` until it returns a
   value in `0x8000..=0x7fffff`.
3. Send a get of `1.3.6.1.2.1.1.1.0` with that user and context. The request times out; with the
   same user and an AES user at a 2- or 4-octet request-id it answers.

A unit-level reproduction is included in the patch below
(`des_family_accepts_a_whole_padding_block`): it builds scoped PDUs whose lengths cover every
residue modulo 8 and pads them as pysnmp does; it fails on the padding of 8 without the fix.

### Proposed fix

Allow up to one whole block (8 octets) for DES and 3DES. This keeps the existing rejection of
longer trailing data and of any trailing data for plaintext and AES, and only widens the DES/3DES
limit by the one case real agents produce. (Ignoring any trailing octets after the scoped PDU
would also fix it, but is a wider change.)

### Patch

```diff
--- a/src/message/v3.rs
+++ b/src/message/v3.rs
@@ -372,7 +372,9 @@
 /// Decode one captured or decrypted scoped-PDU TLV and validate its suffix.
 ///
 /// Plaintext and AES-CFB data must end exactly after the TLV. DES and 3DES
-/// may carry at most seven padding octets from their eight-octet CBC block.
+/// may carry at most one eight-octet CBC block of padding: one to seven
+/// octets, or a whole block when the agent pads a scoped PDU that is a
+/// multiple of eight octets already.
 #[cfg(test)]
 fn decode_scoped_pdu_with_consumption(
     data: Bytes,
@@ -411,7 +413,9 @@
         .with_anomaly_sink(&anomalies);
     let scoped = ScopedPdu::decode(&mut decoder)?;
     let maximum_suffix = match privacy {
-        Some(crate::v3::PrivProtocol::Des | crate::v3::PrivProtocol::Des3) => 7,
+        // Some agents (e.g. pysnmp) always pad with `8 - len % 8` octets, so a
+        // scoped PDU that is already a multiple of 8 gets a whole extra block.
+        Some(crate::v3::PrivProtocol::Des | crate::v3::PrivProtocol::Des3) => 8,
         Some(
             crate::v3::PrivProtocol::Aes128
             | crate::v3::PrivProtocol::Aes192Blumenthal
@@ -1094,7 +1098,7 @@
     #[test]
     fn scoped_pdu_suffix_rules_match_privacy_protocols() {
         let source = "127.0.0.1:161".parse().unwrap();
-        for suffix in 0..=8 {
+        for suffix in 0..=9 {
             let mut bytes = valid_scoped_bytes().to_vec();
             bytes.extend(std::iter::repeat_n(0, suffix));
             let bytes = Bytes::from(bytes);
@@ -1106,7 +1110,7 @@
                     Some(crate::v3::PrivProtocol::Des)
                 )
                 .is_ok(),
-                suffix <= 7
+                suffix <= 8
             );
             assert_eq!(
                 decode_scoped_pdu_with_consumption(
@@ -1116,7 +1120,7 @@
                     Some(crate::v3::PrivProtocol::Des3)
                 )
                 .is_ok(),
-                suffix <= 7
+                suffix <= 8
             );
             assert_eq!(
                 decode_scoped_pdu_with_consumption(
@@ -1148,6 +1152,53 @@
         }
     }
 
+    // An agent that pads the DES/3DES plaintext with `8 - len % 8` octets, as
+    // pysnmp does, appends a whole block when the scoped PDU is a multiple of 8
+    // octets already. The context names of 0 to 7 octets give every length modulo 8, so every
+    // padding from 1 to 8 octets occurs; a ninth octet stays refused.
+    #[test]
+    fn des_family_accepts_a_whole_padding_block() {
+        let source = "127.0.0.1:161".parse().unwrap();
+        let mut paddings = Vec::new();
+        for context_length in 0..8 {
+            let mut bytes = ScopedPdu::new(
+                b"engine".as_slice(),
+                vec![b'c'; context_length],
+                Pdu::get_request(0x8001, &[]),
+            )
+            .encode_to_bytes()
+            .unwrap()
+            .to_vec();
+            let padding = 8 - bytes.len() % 8;
+            paddings.push(padding);
+            bytes.extend(std::iter::repeat_n(0xa5, padding));
+            for protocol in [crate::v3::PrivProtocol::Des, crate::v3::PrivProtocol::Des3] {
+                let scoped = decode_scoped_pdu_with_consumption(
+                    Bytes::from(bytes.clone()),
+                    0,
+                    source,
+                    Some(protocol),
+                )
+                .unwrap_or_else(|error| panic!("{protocol}, padding {padding}: {error}"));
+                assert_eq!(scoped.pdu.request_id, 0x8001);
+                let mut longer = bytes.clone();
+                longer.extend(std::iter::repeat_n(0xa5, 9 - padding));
+                assert!(
+                    decode_scoped_pdu_with_consumption(
+                        Bytes::from(longer),
+                        0,
+                        source,
+                        Some(protocol)
+                    )
+                    .is_err(),
+                    "{protocol}: nine octets after the scoped PDU"
+                );
+            }
+        }
+        paddings.sort_unstable();
+        assert_eq!(paddings, (1..=8).collect::<Vec<_>>());
+    }
+
     #[test]
     fn decrypted_scoped_pdu_errors_use_plaintext_coordinates_and_retain_peer() {
         let source = "192.0.2.80:161".parse().unwrap();
```
