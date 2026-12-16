FROM rust:1.100.1-bookworm@sha256:e8e9a26557403bec5a37ba8b0c3f57ec0992f984ade7dee820071ab418a86b85
RUN apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    clang libclang-dev libssl-dev libsqlite3-dev libasound2-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
    libfontconfig1-dev libxcb-xkb-dev libx11-xcb-dev libxi-dev libxrandr-dev libvulkan-dev libgtk-3-dev libxdo-dev \
    libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev mesa-vulkan-drivers xvfb xauth libfuse2 file patchelf \
    librsvg2-bin appstream desktop-file-utils dbus-x11 libgl1 libegl1 libvulkan1 zsync fuse squashfs-tools \
    g++-mingw-w64-x86-64-posix nsis wixl zip unzip lld llvm wine64 msitools xdotool imagemagick x11-utils fonts-dejavu-core libgl1-mesa-dri && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy && rustup target add x86_64-pc-windows-gnu
ENV HOME=/work/home CARGO_HOME=/work/cargo CARGO_TARGET_DIR=/work/target CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_BUILD_JOBS=6
RUN useradd -u 10001 -U -d /work/home -M builder
USER 10001:10001
WORKDIR /work/src/apps/desktop-gpui