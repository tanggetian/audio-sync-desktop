Name:           audio-sync
Version:        %{pkg_version}
Release:        1%{?dist}
Summary:        Audio Sync for desktop (LAN Wi-Fi audio sync receiver and source)
License:        GPL-3.0-only AND LicenseRef-GPLNC-1.0
URL:            https://github.com/tanggetian/audio-sync-desktop
Packager:       tanggetian <tanggetian@users.noreply.github.com>

BuildArch:      x86_64
AutoReqProv:    yes

%description
Audio Sync for desktop is a LAN Wi-Fi audio sync desktop app (receiver and
source) compatible with Android 1.1.x (protocol v2), featuring low-latency
clock sync, jitter buffering, Opus/PCM/ADPCM codecs, and lossless local
monitor sync on Linux via PulseAudio / PipeWire.

%install
rm -rf %{buildroot}
install -Dm755 %{_sourcedir}/audio-sync %{buildroot}%{_bindir}/audio-sync
install -Dm644 %{_sourcedir}/io.github.tanggetian.audiosync.desktop %{buildroot}%{_datadir}/applications/io.github.tanggetian.audiosync.desktop
install -Dm644 %{_sourcedir}/io.github.tanggetian.audiosync.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/io.github.tanggetian.audiosync.png
install -Dm644 %{_sourcedir}/io.github.tanggetian.audiosync.metainfo.xml %{buildroot}%{_datadir}/metainfo/io.github.tanggetian.audiosync.metainfo.xml
install -Dm644 %{_sourcedir}/LICENSE %{buildroot}%{_licensedir}/%{name}/LICENSE
install -Dm644 %{_sourcedir}/LICENSE.zh-CN %{buildroot}%{_licensedir}/%{name}/LICENSE.zh-CN
install -Dm644 %{_sourcedir}/GPL-3.0.en.txt %{buildroot}%{_licensedir}/%{name}/GPL-3.0.en.txt
install -Dm644 %{_sourcedir}/GPL-3.0.zh-CN.txt %{buildroot}%{_licensedir}/%{name}/GPL-3.0.zh-CN.txt

%files
%license %{_licensedir}/%{name}/LICENSE
%license %{_licensedir}/%{name}/LICENSE.zh-CN
%license %{_licensedir}/%{name}/GPL-3.0.en.txt
%license %{_licensedir}/%{name}/GPL-3.0.zh-CN.txt
%{_bindir}/audio-sync
%{_datadir}/applications/io.github.tanggetian.audiosync.desktop
%{_datadir}/icons/hicolor/256x256/apps/io.github.tanggetian.audiosync.png
%{_datadir}/metainfo/io.github.tanggetian.audiosync.metainfo.xml
