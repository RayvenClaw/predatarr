# Generates the E2E media library: 1-second MKVs with tagged audio and
# subtitle streams, plus external .srt files (SPEC §11 E2E).
FROM alpine:3.25@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e
RUN apk add --no-cache ffmpeg \
 && mkdir -p /media && chmod 1777 /media
COPY docker/e2e/make-media.sh /make-media.sh
USER 1000:1000
ENTRYPOINT ["sh", "/make-media.sh"]
