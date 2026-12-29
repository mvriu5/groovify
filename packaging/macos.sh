#!/bin/bash
# Builds Groovify.app, a ZIP and an installer from the finished release binary.
set -euo pipefail
version=$1
app=dist/Groovify.app
work=$(mktemp -d)
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/groovify "$app/Contents/MacOS/"
cp packaging/Info.plist "$app/Contents/"
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$app/Contents/Info.plist"
mkdir "$work/Groovify.iconset"
for n in 16 32 128 256 512; do
  sips -z "$n" "$n" assets/groovify.png --out "$work/Groovify.iconset/icon_${n}x${n}.png" >/dev/null
  sips -z "$((n * 2))" "$((n * 2))" assets/groovify.png --out "$work/Groovify.iconset/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns "$work/Groovify.iconset" -o "$app/Contents/Resources/Groovify.icns"

# Ad hoc signature: Apple silicon refuses to run unsigned code. This is not notarized.
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" dist/Groovify-macOS-ARM64.zip

# By default the installer updates any copy it finds instead of installing to /Applications.
mkdir "$work/root"
ditto "$app" "$work/root/Groovify.app"
pkgbuild --analyze --root "$work/root" "$work/components.plist"
plutil -replace 0.BundleIsRelocatable -bool NO "$work/components.plist"
pkgbuild --root "$work/root" --component-plist "$work/components.plist" --install-location /Applications \
  --identifier com.github.mvriu5.groovify --version "$version" "$work/Groovify.pkg"
productbuild --package "$work/Groovify.pkg" dist/Groovify-macOS-ARM64.pkg
