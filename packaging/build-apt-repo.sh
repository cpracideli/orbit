#!/usr/bin/env bash
# Builds the Orbit apt repository for GitHub Pages.
#
# Usage: packaging/build-apt-repo.sh <file.deb> <output-dir>
#
# Requires dpkg-deb, apt-ftparchive (package apt-utils) and gpg. The private signing key comes
# from APT_SIGNING_KEY (ASCII-armored key, no passphrase); the workflows pass the same key that
# signs the dnf repository. The Release file is signed (InRelease and Release.gpg) and the
# public key is published alongside as orbit.asc, so that apt can verify it.
set -euo pipefail

deb_file=${1:?missing .deb file argument}
out=${2:?missing output directory argument}

if [ -z "${APT_SIGNING_KEY:-}" ]; then
  echo "APT_SIGNING_KEY is not set; without the key the repository is not published." >&2
  exit 1
fi

GNUPGHOME=$(mktemp -d)
export GNUPGHOME
trap 'rm -rf "$GNUPGHOME"' EXIT

printf '%s\n' "$APT_SIGNING_KEY" | gpg --batch --quiet --import
key_id=$(gpg --batch --with-colons --list-secret-keys | awk -F: '/^sec/ { print $5; exit }')
if [ -z "$key_id" ]; then
  echo "APT_SIGNING_KEY does not contain a private key." >&2
  exit 1
fi

repo="$out/apt"
version=$(dpkg-deb -f "$deb_file" Version)
arch=$(dpkg-deb -f "$deb_file" Architecture)
index="dists/stable/main/binary-$arch"
mkdir -p "$repo/pool/main" "$repo/$index"
cp "$deb_file" "$repo/pool/main/orbit_${version}_${arch}.deb"

(
  cd "$repo"
  apt-ftparchive packages pool/main > "$index/Packages"
  gzip -9 -n -k -f "$index/Packages"
  release=$(mktemp)
  apt-ftparchive \
    -o APT::FTPArchive::Release::Origin=Orbit \
    -o APT::FTPArchive::Release::Label=Orbit \
    -o APT::FTPArchive::Release::Suite=stable \
    -o APT::FTPArchive::Release::Codename=stable \
    -o APT::FTPArchive::Release::Architectures="$arch" \
    -o APT::FTPArchive::Release::Components=main \
    release dists/stable > "$release"
  install -m 644 "$release" dists/stable/Release
  rm -f "$release"
)

gpg --batch --armor --export "$key_id" > "$repo/orbit.asc"
gpg --batch --yes --local-user "$key_id" --clearsign \
  --output "$repo/dists/stable/InRelease" "$repo/dists/stable/Release"
gpg --batch --yes --local-user "$key_id" --armor --detach-sign \
  --output "$repo/dists/stable/Release.gpg" "$repo/dists/stable/Release"

touch "$out/.nojekyll"
echo "apt repository ready at $repo (orbit $version $arch)."
