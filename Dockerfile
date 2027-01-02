# The adapter's image: built from this repository, distroless, non-root, with no
# shell and no package manager. Its health check is the binary asking itself.

FROM rust:1.101.0-alpine3.22@sha256:4074df0a8c7346e3efd35c42988f66b27d059558ec86158f9a6d523aa3fd3ce5 AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs plugin.toml ./
COPY src ./src
RUN cargo build --release --locked --bin plex-adapter \
    && cp target/release/plex-adapter /plex-adapter

FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
COPY --from=build /plex-adapter /plex-adapter
USER nonroot:nonroot
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 CMD ["/plex-adapter", "health"]
ENTRYPOINT ["/plex-adapter"]
