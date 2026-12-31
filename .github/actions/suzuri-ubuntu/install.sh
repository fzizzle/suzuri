#!/usr/bin/env bash
# System packages for the Ubuntu image used by Suzuri's checks.
set -euo pipefail

archives="${RUNNER_TEMP:?}/suzuri-apt"
packages=(
  elfutils gettext-base libasound2-dev libfontconfig-dev libgit2-dev libglib2.0-dev
  libsqlite3-dev libssl-dev libstdc++-12-dev libva-dev libvulkan1 libwayland-dev
  libx11-xcb-dev libxkbcommon-x11-dev libzstd-dev musl-tools pipewire poppler-utils
  xdg-desktop-portal
)
for tool in gcc g++ make cmake clang lld jq git curl; do
  command -v "$tool" >/dev/null || packages+=("$tool")
done
command -v llvm-config >/dev/null || packages+=(llvm)

missing=()
for package in "${packages[@]}"; do
  if [[ "$(dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null || true)" != installed ]]; then
    missing+=("$package")
  fi
done
(("${#missing[@]}")) || exit 0

install_archives() {
  # Let APT order the local packages without access to any remote source.
  sudo apt-get -o Dir::Etc::sourcelist="$archives/empty.list" \
    -o Dir::Etc::sourceparts="$archives/sources" -y --no-upgrade --no-install-recommends \
    --no-remove install "${missing[@]}" "$archives/"*.deb
}

mkdir -p "$archives/sources"
touch "$archives/empty.list"
if [[ -s "$archives/SHA256SUMS" ]]; then
  # A partial restore or damaged archive must be detected before dpkg unpacks it.
  if (cd "$archives" && sha256sum --strict --quiet -c SHA256SUMS) && install_archives; then
    exit 0
  fi
  echo "Cached packages could not be installed. Downloading them again."
fi

rm -f "$archives/"*.deb "$archives/SHA256SUMS"
# Bound the whole fetch. A server sending a trickle never hits APT's idle timeout.
for attempt in 1 2 3; do
  if sudo timeout --kill-after=10s 240s bash -es -- "$archives" "${missing[@]}" <<'APT'
apt=(apt-get -o Acquire::Retries=1 -o Acquire::http::Timeout=15 -o Acquire::https::Timeout=15)
"${apt[@]}" update
"${apt[@]}" -o Dir::Cache::archives="$1" -y --no-upgrade --no-install-recommends --no-remove \
  --download-only install "${@:2}"
APT
  then
    (cd "$archives" && sha256sum -- *.deb > SHA256SUMS)
    install_archives
    exit 0
  else
    echo "Ubuntu package fetch attempt $attempt of 3 ended with exit $?."
  fi
done
exit 1
