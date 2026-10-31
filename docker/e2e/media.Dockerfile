# Generates the E2E media library: 1-second MKVs with tagged audio and
# subtitle streams, plus external .srt files (SPEC §11 E2E).
FROM alpine:3.24@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a
RUN apk add --no-cache ffmpeg \
 && mkdir -p /media && chmod 1777 /media
COPY docker/e2e/make-media.sh /make-media.sh
USER 1000:1000
ENTRYPOINT ["sh", "/make-media.sh"]
