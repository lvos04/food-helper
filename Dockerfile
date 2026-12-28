# syntax=docker/dockerfile:1
FROM rust:1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS build
WORKDIR /src
COPY server/Cargo.toml server/Cargo.lock ./
COPY server/src src
COPY server/data data
COPY server/migrations migrations
COPY server/web web
# Het geheim 'ca' is alleen nodig achter een proxy met eigen certificaat.
RUN --mount=type=secret,id=ca,required=false \
    if [ -f /run/secrets/ca ]; then export CARGO_HTTP_CAINFO=/run/secrets/ca; fi; \
    cargo build --release --locked && strip target/release/leon-food-manager

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
ARG REVISION=onbekend
LABEL org.opencontainers.image.title="Leon Food Manager" \
      org.opencontainers.image.source="https://github.com/lvos04/food-helper" \
      org.opencontainers.image.revision=$REVISION
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /src/target/release/leon-food-manager /usr/local/bin/leon-food-manager
# Eventueel meegeleverde Android-app: latest.json en leon-food-manager.apk
COPY deploy/android/ /app/android/
USER 568:568
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --retries=3 CMD ["leon-food-manager", "gezond"]
ENTRYPOINT ["leon-food-manager"]
