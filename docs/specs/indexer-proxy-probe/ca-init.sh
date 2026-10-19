#!/bin/sh
# linuxserver.io custom init: trust the probe CA system-wide, then let the app start.
cp /probe-ca.pem /usr/local/share/ca-certificates/probe-ca.crt && update-ca-certificates
