# Toolchain image: builds and tests on Linux, cross-compiles for Windows.
FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
    cmake pkg-config mingw-w64 nasm libasound2-dev \
    xvfb xauth imagemagick xdotool libgl1-mesa-dri libegl1 libgl1 libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2 \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy rustfmt && rustup target add x86_64-pc-windows-gnu
ENV CARGO_HOME=/cache/cargo CARGO_TARGET_DIR=/cache/target
RUN mkdir -p /cache && chmod 777 /cache
WORKDIR /work
