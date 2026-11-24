# The node sends the PHP node's positive error codes, against JSON-RPC 2.0

**Observed.** JSON-RPC 2.0 gives the error codes of invalid parameters and of an internal error
as -32602 and -32603. The PHP nodes send them positive, 32602 and 32603, and their jsonrpc
library (im-edge/jsonrpc@61d95f6, `ErrorCode.php`, `Error.php`) knows them only so: it rewrites
a negative -32602 or -32603 that it reads into 32603 with the message
`Got invalid error code -32603. Message was: …`. Icinga Web 2 and the PHP hub read a node's
answers with that library. By the maintainer's decision of 2026-11-24 the Rust node therefore
sends the positive codes on the local socket and over the hub link, as long as PHP code reads its
answers: a deliberate, temporary deviation from JSON-RPC 2.0. It revises the decision of
2026-11-22 for the error codes only; other upstream defects stay fixed. The compatibility
contract records the positive codes, and a test of the suite pins them. The node sends the codes
of JSON-RPC 2.0 once no PHP code reads its answers, with step 2 or the REST adapter.

**Where.** `METHOD_FAILED` in `crates/imedge-adapter-compat/src/lib.rs` and in
`crates/imedge-adapter-php-hub/src/link.rs`, the error codes of the methods of
`crates/imedge-adapter-php-hub/`, which serve the compat RPC's answers over the hub link, and
`error_codes_are_the_php_nodes_positive_ones` in `crates/imedge-contract-tests/tests/suite.rs`.
