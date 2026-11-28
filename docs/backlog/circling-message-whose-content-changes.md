# A circling message whose content changes from lap to lap is not bounded by content

**Observed.** The PHP mesh's messages carry no hop count. Ticket 03 of mesh-hardening bounds a
message that circles along stale routes by a hash of its content: the method, `params`, and extra
properties, but not the id. A request that circles is answered -32004 once `PASSED_ON_SAME_AT_MOST`
passages of it wait, and a notification that comes back within `NOTIFIED_REMEMBERED_FOR` is dropped.

A message whose bytes change on every lap would escape that bound. No PHP source is in the
repository, so the review of ticket 03 could not confirm whether a PHP node re-encodes what it
passes on, for example `{}` to `[]` through `json_decode(..., true)`, or the form of a float. If it
does so in the same way on every lap, the hash changes once and then holds, and the bound applies
one lap later. Only a change that never settles escapes it. Such a request still ends at
`PASSED_ON_AT_MOST` (-32005), but such a notification circles on. A real bound needs a hop count on
the wire, from the protocol of step 2.

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`content`, `Passage`, `Notified`).
