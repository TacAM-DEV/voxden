# Wine for testing the Windows installer without Windows: ./test-installer.sh
# Debian 13: its Wine 10 has bcryptprimitives.dll, without which Rust programs do not start.
FROM debian:13
RUN dpkg --add-architecture i386 && apt-get update -qq \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
    wine wine32 wine64 xvfb xauth >/dev/null \
 && rm -rf /var/lib/apt/lists/*
