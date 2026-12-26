#!/usr/bin/env bash
# Print the dynamic dependencies of the release `lcm` and fail if anything
# outside the operating system appears (ADR-037: one binary per host that needs
# only what the OS provides — macOS: libSystem and libc++, Linux: glibc,
# Windows: the DLLs of Windows itself, with the C runtime linked statically).
#
# usage: tests/ci/check-release-dependencies.sh LCM_BINARY
set -euo pipefail

lcm=$1
echo "size: $(wc -c < "$lcm") bytes"
status=0
reject() {
  echo "FAIL: $1" >&2
  status=1
}

case "${RUNNER_OS:-$(uname -s)}" in
  macOS | Darwin)
    otool -L "$lcm"
    # The first line names the file itself.
    while read -r library _; do
      case "$library" in
        /usr/lib/* | /System/Library/*) ;;
        *) reject "not part of the OS: $library" ;;
      esac
    done < <(otool -L "$lcm" | tail -n +2)
    # The oldest macOS it runs on must be the one it is built for
    # (MACOSX_DEPLOYMENT_TARGET); an older one records it in the older command.
    otool -l "$lcm" | grep -A4 -E 'LC_BUILD_VERSION|LC_VERSION_MIN_MACOSX'
    minimum=$(otool -l "$lcm" | awk '
      /cmd LC_BUILD_VERSION|cmd LC_VERSION_MIN_MACOSX/ { found = 1 }
      found && ($1 == "minos" || $1 == "version") { print $2; exit }')
    if [ "$minimum" != "${MACOSX_DEPLOYMENT_TARGET:?the release sets the oldest macOS}" ]; then
      reject "oldest macOS ${minimum:-unrecorded}, built for $MACOSX_DEPLOYMENT_TARGET"
    fi
    if otool -l "$lcm" | grep -q LC_RPATH; then
      reject "has an rpath"
    fi
    ;;
  Linux)
    ldd "$lcm"
    while read -r library; do
      case "$library" in
        # glibc, and libgcc_s, which the Rust standard library links on
        # linux-gnu (it unwinds panics) and glibc itself loads.
        libc.so.6 | libm.so.6 | libpthread.so.0 | libdl.so.2 | librt.so.1 | \
          ld-linux-x86-64.so.2 | libgcc_s.so.1) ;;
        *) reject "not part of the OS: $library" ;;
      esac
    done < <(readelf -d "$lcm" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')
    if readelf -d "$lcm" | grep -qE '\((RPATH|RUNPATH)\)'; then
      reject "has an rpath"
    fi
    # The oldest glibc the release supports (ADR-037): no newer symbol
    # version may be needed.
    newest=$(objdump -T "$lcm" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)
    echo "newest glibc symbol version (the oldest glibc that runs it): $newest"
    if [ "$(printf '%s\n' "$newest" 2.28 | sort -V | tail -1)" != 2.28 ]; then
      reject "needs glibc $newest, newer than 2.28"
    fi
    ;;
  Windows)
    dumpbin -nologo -dependents "$lcm"
    system=$(cygpath -u "$SYSTEMROOT/System32")
    while read -r library; do
      lower=$(echo "$library" | tr '[:upper:]' '[:lower:]')
      case "$lower" in
        # The C runtime is linked statically (/MT, crt-static), so none of
        # its DLLs may appear, even though the runner has them in System32.
        vcruntime* | msvcp* | ucrtbase* | api-ms-win-crt-*) reject "dynamic C runtime: $library" ;;
        api-ms-win-*) ;;
        *) [ -f "$system/$library" ] || reject "not part of the OS: $library" ;;
      esac
    done < <(dumpbin -nologo -dependents "$lcm" | tr -d '\r' | sed -n 's/^ *\([^ ]*\.[dD][lL][lL]\)$/\1/p')
    ;;
  *)
    echo "unknown host ${RUNNER_OS:-$(uname -s)}" >&2
    exit 1
    ;;
esac
exit $status
