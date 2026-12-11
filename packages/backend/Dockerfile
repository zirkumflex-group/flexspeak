# Built from the repository root, which holds the shared crate:
#   docker build -f packages/backend/Dockerfile -t flexspeak-backend .

# The same Rust as rust-toolchain.toml, so the image builds what CI checks.
FROM rust:1.100.1-trixie AS build
WORKDIR /src

# Dependencies first, against a stand-in for the server's code, so changing only the server
# reuses this layer.
COPY packages/api packages/api
COPY packages/backend/Cargo.toml packages/backend/Cargo.lock packages/backend/
RUN mkdir packages/backend/src \
    && echo 'fn main() {}' > packages/backend/src/main.rs \
    && touch packages/backend/src/lib.rs \
    && cd packages/backend \
    && cargo build --release --locked \
    && rm -rf src

COPY packages/backend/src packages/backend/src
# COPY keeps the files' own times, which can be older than the stand-in's build.
RUN cd packages/backend \
    && touch src/main.rs src/lib.rs \
    && cargo build --release --locked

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
COPY --from=build /src/packages/backend/target/release/flexspeak-backend /usr/local/bin/flexspeak-backend

USER backend
ENV PORT=8787 DATA_DIR=/data
VOLUME /data
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["flexspeak-backend", "healthcheck"]
CMD ["flexspeak-backend"]
