#!/bin/sh
# Prints the license texts of everything compiled into the binary: the crates, the Rust standard
# library and musl. Runs in the image build, whose toolchain and registry it reads (Dockerfile):
#   sh docker/licenses.sh > third-party.txt
# A crate without a license file fails the build until docker/licenses/<crate>.txt has the text.
set -eu
extra=$(dirname "$0")/licenses
crates=$(mktemp)
trap 'rm -f "$crates" "$crates.raw"' EXIT

# Normal and build dependencies for the target the image is built for, not the dev ones.
cargo tree --locked --offline --target "$(rustc -vV | sed -n 's/^host: //p')" \
	-e normal,build --prefix none -f '{p}|{l}' >"$crates.raw"
sed -e 's/ (\*)$//' -e 's/ (proc-macro)//' "$crates.raw" | sort -u >"$crates"
[ "$(wc -l <"$crates")" -gt 100 ] || {
	echo "licenses: cargo tree lists too few crates" >&2
	exit 1
}

section() { printf '\n%s\n%s\n%s\n\n' "$(printf '=%.0s' $(seq 80))" "$1" "$(printf '=%.0s' $(seq 80))"; }

echo "Third-party software in the predatarr binary. predatarr itself is GPL-3.0-only (see LICENSE)."
section "musl libc"
cat "$extra/musl.txt"
section "Rust standard library (MIT OR Apache-2.0)"
cat "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html"
section "SQLite"
echo "The author disclaims copyright to SQLite: it is in the public domain."

while IFS='|' read -r package license; do
	name=$(echo "$package" | cut -d' ' -f1)
	version=$(echo "$package" | cut -d' ' -f2 | sed 's/^v//')
	[ "$name" != predatarr ] || continue
	dir=
	for d in "${CARGO_HOME:-/usr/local/cargo}"/registry/src/*/"$name-$version"; do
		[ ! -d "$d" ] || dir=$d
	done
	[ -n "$dir" ] || {
		echo "licenses: no source of $name $version" >&2
		exit 1
	}
	section "$name $version ($license)"
	found=
	for f in "$dir"/* "$dir"/LICENSES/*; do
		name_in=${f#"$dir"/}
		case $(echo "$name_in" | tr "[:upper:]" "[:lower:]") in
		licen[cs]e* | copying* | unlicense* | notice* | copyright* | patents* | third_party*)
			[ -f "$f" ] || continue
			echo "--- $name_in"
			cat "$f"
			echo
			found=1
			;;
		esac
	done
	if [ -z "$found" ]; then
		[ -f "$extra/$name.txt" ] || {
			echo "licenses: $name $version has no license file; add docker/licenses/$name.txt" >&2
			exit 1
		}
		cat "$extra/$name.txt"
	fi
done <"$crates"
