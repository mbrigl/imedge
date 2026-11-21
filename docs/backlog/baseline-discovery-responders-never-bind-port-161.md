# The baseline's discovery responders never listen on port 161

**Observed.** `Bench.start_simulator(..., sudo=True)` of `bench/baseline.py` passes the numeric
group id as `--process-group`, which snmpsim 1.2 looks up as a name and refuses (`getgrnam(): name
not found: '1000'`). With a group name instead, snmpsim still drops its privileges before it binds,
so nothing listens on port 161 although its log says it does. The discovery of the PHP node sends to
port 161 only, so a run of the baseline in the Dev Container measures the discovery against silence,
and its note says so when the start fails. The contract fixture
(`crates/imedge-contract-tests/php-node.py`) runs snmpsim on unprivileged ports and a UDP relay on
port 161 that binds through sudo and then drops to the invoking user.

**Where.** `bench/baseline.py` (`start_simulator`, `measure_discovery`).
