# The .rpm, built by app/tool/package_linux.sh with
#   rpmbuild -bb --target <x86_64|aarch64> --define 'fb_version X.Y.Z' --define 'fb_root <staged files>'
# It packages the files the script staged (/opt/ferrybeam, the desktop file,
# the icons) as they are: nothing is compiled, stripped or changed here, and
# nothing runs when it is installed or removed. Fedora's desktop-file-utils
# and gtk-update-icon-cache refresh their caches by file triggers.

Name:           ferrybeam
Version:        %{fb_version}
Release:        1
Summary:        Share text and files between your own devices
License:        MIT OR Apache-2.0
URL:            https://ferrybeam.com/
ExclusiveArch:  x86_64 aarch64

# Declared by hand, as shared-library names, so that one package suits
# Fedora and openSUSE alike (their package names differ): the same libraries
# as the .deb's (app/linux/packaging/control says why each).
AutoReqProv:    no
Requires:       libc.so.6(GLIBC_2.34)(64bit)
Requires:       libgcc_s.so.1()(64bit)
Requires:       libstdc++.so.6()(64bit)
Requires:       libgtk-3.so.0()(64bit)
Requires:       libayatana-appindicator3.so.1()(64bit)
Requires:       libdbus-1.so.3()(64bit)
Requires:       libEGL.so.1()(64bit)
Requires:       libGLESv2.so.2()(64bit)

%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none

%description
FerryBeam transfers text and files between your own devices. At least two
devices are required.

%install
cp -a %{fb_root}/. %{buildroot}/

%files
%defattr(-,root,root,-)
/opt/ferrybeam
/usr/share/applications/app.ferrybeam.desktop
/usr/share/icons/hicolor/*/apps/app.ferrybeam.png
