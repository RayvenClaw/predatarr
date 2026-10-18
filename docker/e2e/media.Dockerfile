# Generates the E2E media library: 1-second MKVs with tagged audio and
# subtitle streams, plus external .srt files (SPEC §11 E2E).
FROM alpine:3.22@sha256:5291449c3df73caf6ed85e649dec1b9e818b39a5d8c871e97afc13e9cd5e8fa8
RUN apk add --no-cache ffmpeg \
 && mkdir -p /media && chmod 1777 /media
COPY docker/e2e/make-media.sh /make-media.sh
USER 1000:1000
ENTRYPOINT ["sh", "/make-media.sh"]
