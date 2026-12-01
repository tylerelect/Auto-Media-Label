#!/usr/bin/env bash
set -euo pipefail

app=${1:?Supply the built app bundle path}
identity=${DEVELOPER_ID_APPLICATION:?Set DEVELOPER_ID_APPLICATION to your signing identity}
profile=${NOTARY_PROFILE:?Set NOTARY_PROFILE to your notarytool Keychain profile}
[[ -d "$app/Contents/MacOS" ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

for helper in "$app/Contents/Resources/native/"*; do
    codesign --force --options runtime --timestamp --sign "$identity" "$helper"
done
codesign --force --options runtime --timestamp --sign "$identity" "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --keepParent "$app" "$work/submission.zip"
xcrun notarytool submit "$work/submission.zip" --keychain-profile "$profile" --wait
xcrun stapler staple "$app"
xcrun stapler validate "$app"
spctl --assess --type execute "$app"
