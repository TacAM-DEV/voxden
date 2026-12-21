# Wine for testing the Windows installer without Windows: ./test-installer.sh
FROM debian:12
RUN dpkg --add-architecture i386 && apt-get update -qq \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
    wine wine32 wine64 xvfb xauth >/dev/null \
 && rm -rf /var/lib/apt/lists/*
