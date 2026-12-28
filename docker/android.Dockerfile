# Toolchain image for building, linting, testing and signing the Android app. Used by .github/workflows/android.yaml and
# android/scripts/run.sh; never shipped.
FROM eclipse-temurin:21-jdk@sha256:a23dfdaf46f0fed2a5332565fe504fc02cfe0149ca68f6a58722ab96020cf68d

RUN apt-get update \
 && apt-get install -y --no-install-recommends unzip fontconfig fonts-dejavu-core \
 && rm -rf /var/lib/apt/lists/*

# The two tools are compared with the checksums of Google's own index; the tool then fetches the platform and the build
# tools and registers them, which Gradle insists on. It would send statistics if one let it.
ENV ANDROID_HOME=/opt/android
RUN set -eu; \
    fetch() { curl -fsSL --retry 3 -o /tmp/p.zip "https://dl.google.com/android/repository/$1"; \
              echo "$2  /tmp/p.zip" | sha1sum -c --quiet -; mkdir -p /tmp/p; unzip -q /tmp/p.zip -d /tmp/p; \
              mkdir -p "$(dirname "$3")"; mv /tmp/p/* "$3"; rm -rf /tmp/p /tmp/p.zip; }; \
    fetch commandlinetools-linux-17093898_latest.zip 004febf4fc1c08a429c3a8bb9811ce5b48c69652 $ANDROID_HOME/cmdline-tools/latest; \
    fetch platform-tools_r37.0.3-linux.zip e1579b288a7ae4e9bc28dedec6a154d78b3c04ed $ANDROID_HOME/platform-tools; \
    $ANDROID_HOME/cmdline-tools/latest/bin/android --no-metrics sdk install platforms/android-37.2 build-tools/37.0.0 >/dev/null; \
    mkdir -p $ANDROID_HOME/licenses; printf '\n24333f8a63b6825ea9c5514f83c2829b004d1fee' > $ANDROID_HOME/licenses/android-sdk-license; \
    test -f $ANDROID_HOME/platforms/android-37.2/package.xml; test -x $ANDROID_HOME/build-tools/37.0.0/aapt2; rm -rf /root/.android /root/.cache

ENV GRADLE_USER_HOME=/gradle \
    PATH=/opt/android/platform-tools:/opt/android/build-tools/37.0.0:$PATH
RUN mkdir -p /gradle
WORKDIR /src
