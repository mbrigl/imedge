# The migration of a PHP metric store reads dsMap the wrong way round

**Observed.** In the hash `metrics:ci` of the PHP metrics feature, `dsNames` names the data
sources of a file and `dsMap` maps a value's label to the name of its data source where the two
differ, such as `{"Memory in Byte": "Memory_in_Byte"}` or a label of more than 19 characters
(`schema/php-hub/metrics-feature.md`, *Files and data sources*; the golden files of
`bench/icinga_golden.py` hold it). `php_file` of the PHP-hub adapter reads `dsNames` as labels and
looks each up as a key of `dsMap`, and refuses a file whose `dsMap` names a key that is not in
`dsNames`. So the migration of an edge node refuses every store with a file whose label and data
source differ, and its unit test holds a `dsMap` of the wrong direction. Found by ticket 10 of the
hub, which records the direction from the golden files.

**Where.** `crates/imedge-adapter-php-hub/src/php_node.rs` (`php_file` and its tests), and the
import of a PHP hub's Icinga files by `imedge-hub import` (the README's *Importing a PHP hub's
database*), which reads the same hash.
