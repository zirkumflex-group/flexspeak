# Built from the repository root, which holds the shared crate:
#   docker build -f packages/backend/Dockerfile -t flexspeak-backend .

# The same Rust as rust-toolchain.toml, so the image builds what CI checks; CI reads the version
# from this line. The slim image has the C compiler SQLite and the TLS library need, at about
# half the download.
FROM rust:1.100.1-slim-trixie AS build
WORKDIR /src
# Cargo's own default for a release. CI passes 0 where it only proves that this file builds.
ARG CARGO_PROFILE_RELEASE_OPT_LEVEL=3

# Dependencies first, against stand-ins for the server's code and the shared crate's, so a
# change to either reuses this layer.
COPY packages/api/Cargo.toml packages/api/
COPY packages/backend/Cargo.toml packages/backend/Cargo.lock packages/backend/
RUN mkdir packages/api/src packages/backend/src \
    && echo 'fn main() {}' > packages/backend/src/main.rs \
    && touch packages/api/src/lib.rs packages/backend/src/lib.rs \
    && cd packages/backend \
    && cargo build --release --locked \
    && rm -rf src ../api/src

COPY packages/api/src packages/api/src
COPY packages/backend/src packages/backend/src
# COPY keeps the files' own times, which can be older than the stand-ins' build.
RUN cd packages/backend \
    && touch src/main.rs src/lib.rs ../api/src/lib.rs \
    && cargo build --release --locked

# The finished program alone. CI compiles it outside Docker, where Cargo's cache is, and puts it
# here with `--build-context binary=<folder>`; then the stage above isn't built at all.
FROM scratch AS binary
COPY --from=build /src/packages/backend/target/release/flexspeak-backend /flexspeak-backend

FROM debian:trixie-slim
# The server's group is 10001 as well as its user: a host hands it a socket folder (the
# WebQuery's, chat files') by giving the folder to group 10001, and `useradd --user-group`
# alone picks a system group number instead.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 backend \
    && useradd --system --uid 10001 --gid backend --home-dir /data --shell /usr/sbin/nologin backend \
    && mkdir /data \
    && chown backend:backend /data
COPY --from=binary /flexspeak-backend /usr/local/bin/flexspeak-backend

USER backend
ENV PORT=8787 DATA_DIR=/data
VOLUME /data
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["flexspeak-backend", "healthcheck"]
CMD ["flexspeak-backend"]
