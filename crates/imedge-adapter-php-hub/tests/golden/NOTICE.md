# Certificates of the PHP mesh

Mirrors im-edge/node@65f829b: `php-ca.pem` is the CA certificate a PHP hub of
`crates/imedge-contract-tests/php-mesh.py` gave through `ca.getCaCertificate` on 2026-11-22, and
`php-hub.pem` the certificate that CA signed for the hub's listener, of the hub
`f1fee063-8fce-48bb-9490-30251b0f5fdb`. Both are public certificates of a test run; no key and no
upstream file is copied. The change stream entries of the PHP node, which the translation is held
to, are in [`imedge-php-schema`](../../../imedge-php-schema/tests/golden/NOTICE.md).

The repositories of im-edge these files rest on are under the MIT License; their copyright notice
and licence text stand in [`THIRD-PARTY-NOTICES.md`](../../../../THIRD-PARTY-NOTICES.md).
