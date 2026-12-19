FROM docker.io/library/node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS geoip
COPY collector/fetch-geoip.mjs /fetch-geoip.mjs
RUN node /fetch-geoip.mjs 2026-10 1.0.18 c839d407f85a1e0bddba354cef16b2c398182d1c34ed8d985555dce134b36b14 /dbip-city-lite.mmdb \
 && test "$(stat -c %s /dbip-city-lite.mmdb)" -gt 1000000

FROM docker.io/otel/opentelemetry-collector-contrib:0.167.0@sha256:f563e1c93442c64c14b6922c9ec92ef611b74af509987e17014e685d64f2b8d0
COPY --from=geoip /dbip-city-lite.mmdb /etc/otelcol-contrib/dbip-city-lite.mmdb
COPY collector/config.yaml /etc/otelcol-contrib/config.yaml
