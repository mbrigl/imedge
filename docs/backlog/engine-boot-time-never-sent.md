# The PHP node sent no system_engine_boot_time on the recorded walks

**Observed.** The section *Change stream entries* of `schema/php-hub/central-schema.md` lists
`system_engine_boot_time` among the columns the entries of `snmp_system_info` carry. On the
recorded walks the PHP node never asked for `snmpEngineTime` and its entries had no such member,
not even null; the table of the section *Tables* says the SNMPv3 values come from the engine
discovery. The walks were served over SNMPv2c only. Whether an SNMPv3 target makes the PHP node
send the boot count and time from its engine discovery, and so a different row, is not verified;
the translation omits the column.

**Where.** `schema/php-hub/central-schema.md`, `crates/imedge-adapter-php-hub/src/translation.toml`,
`bench/golden.py` (it serves v2c only).
