# invoicy-server. See docs/server.md.
#
#   docker build -t invoicy-server .
#   docker run -d -p 8080:8080 -v invoicy-data:/data \
#     -e INVOICY_USER=… -e INVOICY_PASSWORD=… invoicy-server

FROM rust:1-bookworm AS build
ARG TARGETPLATFORM
WORKDIR /src
COPY . .
# Multi-platform builds run in parallel: the registry cache is shared but
# locked (concurrent unpacking fails), and each platform has its own target
# directory (their build outputs must not mix).
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=invoicy-target-$TARGETPLATFORM,sharing=locked \
    cargo build --release --locked -p invoicy-server \
    && cp target/release/invoicy-server /usr/local/bin/

FROM debian:bookworm-slim
# CA certificates for AFIP's web services. No fonts: invoicy bundles its own.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 1000 --home-dir /data invoicy \
    && mkdir /data && chown invoicy /data
COPY --from=build /usr/local/bin/invoicy-server /usr/local/bin/invoicy-server

USER invoicy
ENV INVOICY_DATA=/data \
    INVOICY_LISTEN=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["invoicy-server"]
CMD ["serve"]
