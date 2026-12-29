# The Crabaret server with its web app, in a small image. Build it with scripts/build-image.sh, which prepares the web app.
#
# Two folders matter: /data (users, progress, settings; must be writable) and /media (your films and series; read only is enough).
# The image has no FFmpeg. An administrator can add the converter in Settings, which puts it in /data and converts the sound
# of films only; the picture of a film can be converted by the phone app alone. MODULE_TOKEN stays unset on purpose: with it
# the server would tell players that the phone app converts, nothing would answer, and the converter would not be used.

# Runs on the machine that builds, whatever the image is for, so an arm64 image needs no emulator
FROM --platform=$BUILDPLATFORM docker.io/tonistiigi/xx:1.6.1 AS xx
FROM --platform=$BUILDPLATFORM docker.io/library/rust:1-alpine3.22 AS build
COPY --from=xx / /
RUN apk add --no-cache clang lld
ARG TARGETPLATFORM
RUN xx-apk add --no-cache musl-dev gcc
# For xx-verify, which makes sure that the program fits the processor and needs no other files
RUN apk add --no-cache file python3
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY server ./server
# Not built here, but it belongs to the same workspace
COPY desktop ./desktop
COPY packaging/licences.py packaging/INTER-LICENSE.txt ./packaging/
ARG JOBS=2
RUN xx-cargo build --release --locked -j "$JOBS" -p media-server --target-dir /target
RUN install -Dm755 "/target/$(xx-cargo --print-target-triple)/release/media-server" /out/usr/local/bin/media-server \
 && xx-verify --static /out/usr/local/bin/media-server \
 && install -d /out/data /out/media \
 && python3 -I packaging/licences.py "$(xx-cargo --print-target-triple)" /out/THIRD-PARTY.txt media-server

# No RUN below this line: it would need an emulator when the image is for another kind of processor
FROM docker.io/library/alpine:3.22
LABEL org.opencontainers.image.title="Crabaret server" \
      org.opencontainers.image.description="A small media server that speaks the Jellyfin API. A separate project, not made or endorsed by the Jellyfin team." \
      org.opencontainers.image.source="https://github.com/bee-zed/crabaret" \
      org.opencontainers.image.licenses="GPL-3.0-or-later"
COPY --from=build /out/usr/local/bin/media-server /usr/local/bin/media-server
COPY --from=build --chown=1000:1000 /out/data /data
COPY --from=build /out/media /media
COPY LICENSE LICENSE-GPL-3 /usr/share/licenses/crabaret/
COPY --from=build /out/THIRD-PARTY.txt /usr/share/licenses/crabaret/
COPY deploy/web /usr/share/crabaret/web
# Folders can be chosen only inside /media
ENV MODULE_ROOTS=/media
USER 1000:1000
VOLUME ["/data"]
EXPOSE 16192/tcp 7359/udp
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD wget -q -O /dev/null http://127.0.0.1:16192/System/Info/Public || exit 1
# The port is fixed here, so that a change in Settings cannot cut the container off
ENTRYPOINT ["media-server", "--data", "/data", "--web", "/usr/share/crabaret/web", "--port", "16192"]
