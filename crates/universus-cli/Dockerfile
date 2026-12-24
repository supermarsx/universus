# Builds only the command `universus`, for the starters ./universus and universus.ps1:
#
#   docker build -f crates/universus-cli/Dockerfile --build-arg TARGET=x86_64-unknown-linux-musl .
#
# The container writes the program to its output. The Linux ones need no library of the
# machine, so they start on every distribution.
FROM rust:1.95.0-slim-bookworm@sha256:d7482085ff5b415f84dba5647ae71606650bdef00db7aeb69f4b3d170c3e4082 AS builder
ARG TARGET
WORKDIR /build
RUN case "$TARGET" in \
        *-windows-gnu) apt-get update && apt-get install -y --no-install-recommends gcc-mingw-w64-x86-64 ;; \
        *-linux-musl) ;; \
        *) echo "TARGET must be ...-linux-musl or x86_64-pc-windows-gnu" >&2; exit 1 ;; \
    esac \
    && rustup target add "$TARGET"
# Outside of the workspace, so that the rest of the game is not looked at. The lock file
# keeps the versions; cargo only drops from it what this program does not use.
COPY Cargo.lock ./
COPY crates/universus-cli/Cargo.toml ./
COPY crates/universus-cli/src ./src
RUN cargo build --release --target "$TARGET" \
    && cp target/"$TARGET"/release/universus /universus 2>/dev/null \
    || cp target/"$TARGET"/release/universus.exe /universus

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
COPY --from=builder /universus /universus
ENTRYPOINT ["cat", "/universus"]
