# The cloud API and the owner's back office it serves.
# Build from the repository root:  docker build -f apps/cloud-api/Dockerfile .
FROM rust:1.97-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p cloud-api

# The back office (apps/pos in the browser). The CLI and the crates are one version of NSH.
# `nsh` first builds the app for this machine, which on Linux needs GTK 4.14 or newer.
FROM rust:1.97-trixie AS site
RUN apt-get update && apt-get install -y --no-install-recommends libgtk-4-dev libdbus-1-dev clang \
 && rustup target add wasm32-unknown-unknown \
 && cargo install nsh-cli --version 0.11.1 --locked
WORKDIR /src
COPY . .
RUN cd apps/pos && nsh package --target web --out /site && mv "/site/Sale OS" /site/web

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 pos
COPY --from=build /src/target/release/cloud-api /usr/local/bin/cloud-api
COPY --from=site /site/web /srv/web
USER pos
ENV POS_BIND_ADDR=0.0.0.0:8080 POS_WEB_DIR=/srv/web
EXPOSE 8080
ENTRYPOINT ["cloud-api"]
CMD ["serve"]
