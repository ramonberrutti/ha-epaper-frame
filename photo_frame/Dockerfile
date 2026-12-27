# frame-app is one static file, so nothing else is needed.
# bin/ is filled by scripts/package-app.sh.
FROM scratch
ARG BUILD_VERSION
ARG TARGETARCH
COPY bin/${TARGETARCH}/frame-app /frame-app
LABEL \
  io.hass.version="${BUILD_VERSION}" \
  io.hass.type="app" \
  io.hass.arch="aarch64|amd64"
CMD ["/frame-app"]
