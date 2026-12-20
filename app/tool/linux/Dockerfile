# The image app/tool/linux_docker.sh builds and tests the Linux app in, on an
# x86-64 or an ARM (arm64) computer; the app is built for the computer's own
# architecture.
# Ubuntu 22.04 is the oldest system a FerryBeam build has to run on: what is
# compiled here against its glibc and GTK also runs on every newer release.
FROM ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git unzip xz-utils zip rsync file \
    clang cmake ninja-build pkg-config \
    libgtk-3-dev liblzma-dev libstdc++-12-dev \
    libayatana-appindicator3-dev libdbus-1-dev \
    xvfb dbus-x11 at-spi2-core \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.0 -c clippy -c rustfmt
# Flutter publishes its SDK archive for x86-64 Linux only. On ARM (arm64) the
# same version comes from its git tag, and the first `flutter` command fetches
# the Dart SDK for this computer.
RUN case "$(uname -m)" in \
      x86_64) curl -sSfL https://storage.googleapis.com/flutter_infra_release/releases/stable/linux/flutter_linux_3.50.0-stable.tar.xz | tar -xJ -C /opt ;; \
      aarch64) git clone --quiet --depth 1 --branch 3.50.0 https://github.com/flutter/flutter.git /opt/flutter ;; \
      *) echo "no Flutter for $(uname -m)" >&2; exit 1 ;; \
    esac \
 && git config --global --add safe.directory '*'
ENV PATH=/opt/flutter/bin:/opt/cargo/bin:$PATH
RUN flutter config --no-analytics --enable-linux-desktop && flutter precache --linux && flutter --version
# To start the app without a screen (xvfb-run) with software rendering.
RUN apt-get update && apt-get install -y --no-install-recommends \
    libegl1 libgles2 libgl1-mesa-dri libglx-mesa0 xauth \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /work
# To build the .rpm package (app/tool/package_linux.sh); dpkg-deb for the
# .deb is part of the base system.
RUN apt-get update && apt-get install -y --no-install-recommends rpm \
 && rm -rf /var/lib/apt/lists/*
