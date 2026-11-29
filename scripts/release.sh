#!/bin/bash
# Publish an Escrevoz version: bump, build, DMG, cask, commit, push, GitHub release.
# Usage: scripts/release.sh 0.10.5 notes.md
# The cask lives in this repo (the brew tap is LimaJoota/escrevoz itself), so it is
# updated in the same commit as the version, and the local tap is pulled at the end:
# brew refreshes taps only once a day, so `brew upgrade` would still see the old cask.
set -euo pipefail
V=${1:?version, e.g. 0.10.5}
NOTES=${2:?release notes file}
[ -f "$NOTES" ] || { echo "no notes file: $NOTES"; exit 1; }
cd "$(dirname "$0")/.."
[ "$(git branch --show-current)" = pessoal ] || { echo "run on branch pessoal"; exit 1; }
git diff --quiet HEAD -- package.json src-tauri Casks || { echo "commit or drop your changes first"; exit 1; }
git fetch -q escrevoz
git merge-base --is-ancestor escrevoz/main HEAD || { echo "escrevoz/main has commits you lack"; exit 1; }

sed -i '' -E "s/^(  \"version\": )\"[^\"]+\"/\1\"$V\"/" package.json src-tauri/tauri.conf.json
sed -i '' -E "3s/^version = \"[^\"]+\"/version = \"$V\"/" src-tauri/Cargo.toml
perl -0pi -e "s/(name = \"handy\"\nversion = )\"[^\"]+\"/\1\"$V\"/" src-tauri/Cargo.lock

export PATH="/opt/homebrew/opt/rustup/bin:$PATH" CMAKE_POLICY_VERSION_MINIMUM=3.5
# A fixed local certificate keeps macOS permissions across updates; an ad-hoc
# signature changes every build, so macOS asks for every permission again.
SIGNER="Escrevoz Local"
[[ "$(security find-identity -p codesigning)" == *"\"$SIGNER\""* ]] || { echo "missing signing certificate: $SIGNER"; exit 1; }
export APPLE_SIGNING_IDENTITY="$SIGNER"
nice -n 19 bun run tauri build --bundles app --config '{"bundle":{"createUpdaterArtifacts":false}}'

APP=src-tauri/target/release/bundle/macos/Escrevoz.app
[ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist")" = "$V" ]
# Captured first: with pipefail, grep -q closing the pipe early fails the check.
SIGNED=$(codesign -dvv "$APP" 2>&1)
[[ "$SIGNED" == *"Authority=$SIGNER"* ]] || { echo "app is not signed by $SIGNER"; exit 1; }
WORK=$(mktemp -d)
DMG="$WORK/Escrevoz_${V}_aarch64.dmg"
mkdir "$WORK/src" && cp -R "$APP" "$WORK/src/" && ln -s /Applications "$WORK/src/Applications"
hdiutil create -quiet -volname Escrevoz -srcfolder "$WORK/src" -format UDZO "$DMG"
hdiutil verify -quiet "$DMG"
SHA=$(shasum -a 256 "$DMG" | cut -d' ' -f1)
sed -i '' -E "s/^  version \"[^\"]+\"/  version \"$V\"/; s/^  sha256 \"[0-9a-f]+\"/  sha256 \"$SHA\"/" Casks/escrevoz.rb
grep -q "version \"$V\"" Casks/escrevoz.rb && grep -q "$SHA" Casks/escrevoz.rb

git add package.json src-tauri/tauri.conf.json src-tauri/Cargo.toml src-tauri/Cargo.lock Casks/escrevoz.rb
git commit -qm "chore: release $V"
git push -q escrevoz pessoal:main
gh release create "v$V" -R LimaJoota/escrevoz --target main --title "Escrevoz $V" --notes-file "$NOTES" "$DMG"
curl -sfLI -o /dev/null "https://github.com/LimaJoota/escrevoz/releases/download/v$V/Escrevoz_${V}_aarch64.dmg"

TAP=$(brew --repository limajoota/escrevoz 2>/dev/null || true)
[ -d "$TAP/.git" ] && git -C "$TAP" pull -q --ff-only
brew outdated --cask --greedy escrevoz || true
rm -rf "$WORK"
echo "Escrevoz $V published; run: brew upgrade --cask escrevoz"
