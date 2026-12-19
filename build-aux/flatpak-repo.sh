#!/bin/sh
# Builds the Flatpak repository that GitHub Pages serves, from release
# bundles. The repository is made fresh each time: Pages keeps no state
# between deploys, and clients only need the latest commit to update.
#
#   build-aux/flatpak-repo.sh OUT_DIR BASE_URL GPG_KEY_ID BUNDLE...
#
# BASE_URL is where OUT_DIR will be served, e.g.
# https://microlift.github.io/butter. The key must already be in the GPG
# keyring (or in GNUPGHOME) and must not need a passphrase.
set -eu

if [ "$#" -lt 4 ]; then
    echo "usage: $0 OUT_DIR BASE_URL GPG_KEY_ID BUNDLE..." >&2
    exit 2
fi

out=$1
base_url=${2%/}
key_id=$3
shift 3

APP_ID=io.github.microlift.butter
TITLE=Butter
REMOTE_NAME=butter
HOMEPAGE=https://github.com/microlift/butter
RUNTIME_REPO=https://dl.flathub.org/repo/flathub.flatpakrepo
icon=$(dirname "$0")/../data/icons/hicolor/scalable/apps/$APP_ID.svg

rm -rf "$out"
mkdir -p "$out"
ostree init --mode=archive-z2 --repo="$out/repo"

for bundle in "$@"; do
    flatpak build-import-bundle --gpg-sign="$key_id" --no-update-summary \
        "$out/repo" "$bundle"
done

# Writes the summary that clients read first, and the appstream branch
# software centers use to show the app.
flatpak build-update-repo --gpg-sign="$key_id" --title="$TITLE" "$out/repo"

# Clients pin this key when they add the remote, and check every commit and
# summary against it.
gpg_key=$(gpg --export "$key_id" | base64 -w 0)
if [ -z "$gpg_key" ]; then
    echo "GPG key $key_id has no public key to export" >&2
    exit 1
fi

# Every bundle carries the same branch; the manifest does not set one.
branch=$(flatpak repo --branches "$out/repo" | cut -f 1 |
    sed -n "s|^app/$APP_ID/[^/]*/||p" | head -n 1)
branch=${branch:-master}

cp "$icon" "$out/$APP_ID.svg"

cat >"$out/$REMOTE_NAME.flatpakrepo" <<EOF
[Flatpak Repo]
Title=$TITLE
Url=$base_url/repo/
Homepage=$HOMEPAGE
Icon=$base_url/$APP_ID.svg
GPGKey=$gpg_key
EOF

cat >"$out/$APP_ID.flatpakref" <<EOF
[Flatpak Ref]
Title=$TITLE
Name=$APP_ID
Branch=$branch
Url=$base_url/repo/
SuggestRemoteName=$REMOTE_NAME
Homepage=$HOMEPAGE
Icon=$base_url/$APP_ID.svg
RuntimeRepo=$RUNTIME_REPO
IsRuntime=false
GPGKey=$gpg_key
EOF
