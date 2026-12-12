#!/usr/bin/env bash
set -euo pipefail
umask 077
tools=$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -1)
key=$(mktemp -d)
trap 'rm -rf "$key"' EXIT
mkdir -p previous dist-release
apk=android-client/app/build/outputs/apk/release/app-release-unsigned.apk
if [[ $REHEARSE == yes ]]; then
  export STORE_PASS KEY_PASS
  STORE_PASS=$(openssl rand -hex 24)
  KEY_PASS=$STORE_PASS
  KEY_ALIAS=ci
  keytool -genkeypair -keystore "$key/signing" -storepass:env STORE_PASS -keypass:env KEY_PASS \
    -alias "$KEY_ALIAS" -keyalg RSA -keysize 2048 -validity 2 -dname "CN=Feather CI only"
else
  : "${KEYSTORE:?Missing release keystore}" "${KEY_ALIAS:?Missing alias}" "${STORE_PASS:?Missing store password}" "${KEY_PASS:?Missing key password}"
  printf %s "$KEYSTORE" | base64 -d > "$key/signing"
  unset KEYSTORE
fi
sign() {
  "$tools/apksigner" sign --ks "$key/signing" --ks-key-alias "$KEY_ALIAS" \
    --ks-pass env:STORE_PASS --key-pass env:KEY_PASS --out "$1" "$apk"
  "$tools/apksigner" verify "$1"
}
sign dist-release/feather-android.apk
if [[ $REHEARSE == yes ]]; then
  # The old public debug key is unavailable. Test the upgrade mechanism
  # with a lower version signed by this run's temporary key.
  python3 os-builder/release.py stamp v0.1.0
  (cd android-client && ./gradlew --no-daemon :app:assembleRelease)
  sign previous/feather-android.apk
else
  gh release download --pattern feather-android.apk --dir previous
fi
"$tools/aapt" dump badging dist-release/feather-android.apk > "$key/badging"
grep -F "versionName='${TAG#v}'" "$key/badging"
if grep -q application-debuggable "$key/badging"; then exit 1; fi
