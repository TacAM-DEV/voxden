# The server. Build from the repository root.
FROM rust:1-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p voxden-server

FROM debian:bookworm-slim
COPY --from=build /src/target/release/voxden-server /usr/local/bin/
RUN useradd --uid 1000 voxden && mkdir /data && chown voxden /data
USER voxden
VOLUME /data
EXPOSE 9990/udp
ENTRYPOINT ["voxden-server", "/data"]
