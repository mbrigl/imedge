# LICENSE-PENDING(im-edge/node@65f829b): interface — service name, user, home, and socket path of
# the PHP node's package, kept for the switch of a site. No file of it is copied.
# The RPM of the Rust node. packaging/build-rpm.sh builds it from release binaries; it defines
# version, imedge_binary, compare_binary, and the directory of the files beside this spec.
%define service_user imedge
%define service_group imedge
%define service_home /var/lib/%{service_user}
%define config_file %{_sysconfdir}/imedge/node.toml
%global debug_package %{nil}

Name:           imedge-node-rust
Version:        %{version}
Release:        1%{?dist}
Summary:        IMEdge node, rewritten in Rust
License:        MIT
URL:            https://github.com/im-edge
# The PHP node's package installs the same program and service.
Conflicts:      imedge-node
# The binaries are static: they require no shared library. The node runs rrdcached and rrdtool as
# programs for its metric stores.
AutoReq:        no
Requires:       rrdtool

%description
The IMEdge node as one statically linked program: the service imedge with the local socket
/run/imedge/node.sock.

%prep

%build

%install
install -D -m 0755 %{imedge_binary} %{buildroot}%{_bindir}/imedge
install -D -m 0755 %{packaging_dir}/imedge-rollback-php.sh %{buildroot}%{_sbindir}/imedge-rollback-php
install -D -m 0755 %{compare_binary} %{buildroot}%{_bindir}/imedge-shadow-compare
install -D -m 0644 %{packaging_dir}/imedge.service %{buildroot}%{_unitdir}/imedge.service
install -D -m 0644 %{packaging_dir}/imedge.tmpfiles %{buildroot}%{_tmpfilesdir}/imedge.conf
install -d -m 0755 %{buildroot}%{_sysconfdir}/imedge

%pre
getent group %{service_group} >/dev/null || groupadd -r %{service_group}
getent passwd %{service_user} >/dev/null || useradd -r -g %{service_group} \
  -d %{service_home} -s /sbin/nologin %{service_user}
install -d -o %{service_user} -g %{service_group} -m 0750 %{service_home}

%post
systemd-tmpfiles --create %{_tmpfilesdir}/imedge.conf >/dev/null 2>&1 || :
if [ ! -e %{config_file} ]; then
  if [ -e %{service_home}/.imedge/node.json ]; then
    echo "imedge: switch the PHP edge node with imedge migrate-php, as the README's runbook says"
  else
    %{_bindir}/imedge init --group %{service_group} --output %{config_file}
  fi
fi
systemctl daemon-reload >/dev/null 2>&1 || :

%preun
if [ "$1" -eq 0 ]; then
  systemctl --no-reload disable --now imedge.service >/dev/null 2>&1 || :
fi

%postun
systemctl daemon-reload >/dev/null 2>&1 || :
if [ "$1" -ge 1 ]; then
  systemctl try-restart imedge.service >/dev/null 2>&1 || :
fi

%files
%{_bindir}/imedge
%{_sbindir}/imedge-rollback-php
%{_bindir}/imedge-shadow-compare
%{_unitdir}/imedge.service
%{_tmpfilesdir}/imedge.conf
%dir %{_sysconfdir}/imedge
