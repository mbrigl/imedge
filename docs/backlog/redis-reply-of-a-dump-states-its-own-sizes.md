# A Redis reply of a PHP node's dump states its own sizes

**Observed.** `read_reply` of `crates/imedge-adapter-php-hub/src/php_node.rs`, the reader of a PHP
node's dump during `imedge migrate-php`, bounds a line of a reply since ticket 04 of the design
revision of 2026-11-26. A bulk string still allocates the length its `$` line states, and an
array reserves the count its `*` line states, before a byte of either arrives. The peer is a
Redis server the node starts on a copy of the dump, on a socket in a private directory, so only a
broken or crafted dump states a size beyond what it holds. No lint sees a size read from the
wire; the convention "Every input from outside names its bound" asks for a limit and a test.

**Where.** `crates/imedge-adapter-php-hub/src/php_node.rs`, `read_reply`.
