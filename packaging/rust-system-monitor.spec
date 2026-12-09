# RPM .spec for rust-system-monitor
# SPDX-License-Identifier: GPL-2.0-or-later
# Build: rpmbuild -ba packaging/rust-system-monitor.spec

%global app_id com.github.rust-system-monitor
%global bin_name rust-system-monitor

Name:           rust-system-monitor
Version:        0.1.0
Release:        1%{?dist}
Summary:        High-performance Rust reimplementation of GNOME System Monitor

License:        GPLv2+
URL:            https://github.com/AdamGabriel1/rust-system-monitor
Source0:        %{url}/archive/v%{version}/%{name}-%{version}.tar.gz

BuildRequires:  rust-toolset
BuildRequires:  pkg-config
BuildRequires:  gtk4-devel >= 4.12
BuildRequires:  libadwaita-devel >= 1.5
BuildRequires:  cairo-devel
BuildRequires:  pango-devel
BuildRequires:  glib2-devel

Requires:       gtk4 >= 4.12
Requires:       libadwaita >= 1.5
Recommends:     polkit

%description
Rust System Monitor is a process and resource monitor that aims to be
significantly lighter on RAM and CPU than the upstream GNOME System
Monitor, while adding GPU monitoring and temperature sensors that the
upstream project lacks. Built with Rust, GTK 4 and libadwaita, using
the pure-Rust sysinfo and procfs crates for data collection instead of
libgtop2.

%prep
%setup -q

%build
cargo build --release

%install
install -Dpm 0755 target/release/%{bin_name} \
    %{buildroot}%{_bindir}/%{bin_name}
install -Dpm 0644 data/%{app_id}.desktop \
    %{buildroot}%{_datadir}/applications/%{app_id}.desktop
install -Dpm 0644 data/%{app_id}.appdata.xml \
    %{buildroot}%{_datadir}/metainfo/%{app_id}.appdata.xml
install -Dpm 0644 data/icons/scalable/%{app_id}.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
install -Dpm 0644 data/icons/symbolic/%{app_id}-symbolic.svg \
    %{buildroot}%{_datadir}/icons/hicolor/symbolic/apps/%{app_id}-symbolic.svg
install -Dpm 0644 data/polkit/%{app_id}.policy \
    %{buildroot}%{_datadir}/polkit-1/actions/%{app_id}.policy

%check
# Skip tests in the RPM build environment: they read /proc and may fail
# in mock/koji sandboxes.

%files
%license LICENSE
%doc README.md
%{_bindir}/%{bin_name}
%{_datadir}/applications/%{app_id}.desktop
%{_datadir}/metainfo/%{app_id}.appdata.xml
%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
%{_datadir}/icons/hicolor/symbolic/apps/%{app_id}-symbolic.svg
%{_datadir}/polkit-1/actions/%{app_id}.policy

%changelog
* Mon Nov 16 2026 Rust System Monitor Team <maintainers@rust-system-monitor.example> - 0.1.0-1
- Initial package.
