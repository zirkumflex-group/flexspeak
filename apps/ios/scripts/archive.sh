#!/bin/bash
# Builds a signed App Store archive of the iPhone app and exports it, or sends it to TestFlight.
# Run on a Mac with Xcode signed in to the RIDR GmbH team (UZ6LYKHA7N). Over SSH, unlock the
# login keychain in the same session first.
#
#   apps/ios/scripts/archive.sh            # archive + export to apps/ios/build/
#   apps/ios/scripts/archive.sh --upload   # archive + upload to App Store Connect
#
# Build number (CFBundleVersion): UTC date and time, YYYYMMDD.HHMM (minutes without leading
# zeros), so every archive is higher than the last without a counter to keep.
set -euo pipefail
cd "$(dirname "$0")/.."

day=$(date -u +%Y%m%d)
minute=$(( 10#$(date -u +%H%M) ))
build="$day.$minute"
archive="build/Flexspeak-$build.xcarchive"
destination=export
[[ "${1:-}" == "--upload" ]] && destination=upload

xcodegen generate
xcodebuild -project Flexspeak.xcodeproj -scheme Flexspeak -configuration Release \
  -destination 'generic/platform=iOS' -derivedDataPath build -archivePath "$archive" \
  DEVELOPMENT_TEAM=UZ6LYKHA7N CODE_SIGN_STYLE=Automatic CURRENT_PROJECT_VERSION="$build" \
  -allowProvisioningUpdates archive

plist=$(mktemp -t flexspeak-export).plist
sed "s/__DESTINATION__/$destination/" scripts/ExportOptions.plist > "$plist"
xcodebuild -exportArchive -archivePath "$archive" -exportOptionsPlist "$plist" \
  -exportPath "build/export-$build" -allowProvisioningUpdates
echo "Flexspeak $build: $archive, build/export-$build ($destination)"
