# The baseline's MariaDB refuses its user where `USER` is not set

**Observed.** On 2026-12-20 the tests of the MySQL mode failed in the Dev Container, whose shell
had no variable `USER`. `mariadb-install-db` with `--auth-root-authentication-method=socket` names
the administrator after `USER`, and takes root without it. Every query of the test's user was then
refused until the start gave up after 60 seconds.

`bench/baseline.py` calls `mariadb-install-db` the same way in two places, and its clients connect
as `getpass.getuser()`, which finds the user without `USER`. By reading, a baseline started without
the variable gives up the same way. It was not run.

**Where.** `bench/baseline.py`, both functions `start_mariadb`.

**Next.** Pass `--auth-root-socket-user` with `getpass.getuser()` in both places, and run the
baseline once without `USER`.
