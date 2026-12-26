#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

if ! java -version >/dev/null 2>&1; then
  for cand in /opt/homebrew/opt/openjdk@17/bin /usr/local/opt/openjdk@17/bin; do
    if [[ -x "$cand/javac" ]]; then
      export PATH="$cand:$PATH"
      break
    fi
  done
fi

resolve_sdk() {
  if [[ -n "${ANDROID_HOME:-}" && -d "${ANDROID_HOME}" ]]; then
    echo "$ANDROID_HOME"; return
  fi
  for cand in "$HOME/Library/Android/sdk" "$HOME/Android/Sdk" "/opt/homebrew/share/android-commandlinetools"; do
    if [[ -d "$cand/build-tools/34.0.0" && -f "$cand/platforms/android-34/android.jar" ]]; then
      echo "$cand"; return
    fi
  done
  echo "Android SDK not found (need build-tools/34.0.0 and platforms/android-34/android.jar)" >&2
  exit 1
}

calc_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$@"
  else
    shasum -a 256 "$@"
  fi
}

SDK="$(resolve_sdk)"
BUILD_TOOLS="$SDK/build-tools/34.0.0"
ANDROID_JAR="$SDK/platforms/android-34/android.jar"

if [[ "${1:-}" == "--test" ]]; then
  TMP_CLS="$(mktemp -d)"
  trap 'rm -rf "$TMP_CLS"' EXIT
  javac -encoding UTF-8 --release 8 -classpath "$ANDROID_JAR" -d "$TMP_CLS" \
    src/top/lanagent/homeagent/*.java src/hev/sockstun/*.java tests/*.java
  java -ea -cp "$TMP_CLS:$ANDROID_JAR" top.lanagent.homeagent.HomeAgentTest
  exit 0
fi

VERSION_CODE="${VERSION_CODE:-3}"
VERSION_NAME="${VERSION_NAME:-1.0.2}"
OUT_DIR="build"
OUT_APK="$OUT_DIR/home-agent-v${VERSION_NAME}-arm64.apk"
LIB_CACHE="libs-arm64"
mkdir -p "$OUT_DIR" "$LIB_CACHE"

ensure_libs() {
  local need=0
  for f in libeasytier.so libeasytiercli.so libhev-socks5-tunnel.so; do
    [[ -s "$LIB_CACHE/$f" ]] || need=1
  done
  [[ "$need" -eq 0 ]] && return 0

  if [[ -n "${BUNDLE_LIB_DIR:-}" && -d "${BUNDLE_LIB_DIR}" ]]; then
    for f in libeasytier.so libeasytiercli.so libhev-socks5-tunnel.so; do
      cp "$BUNDLE_LIB_DIR/$f" "$LIB_CACHE/$f"
    done
    return 0
  fi

  local tmp_dl
  tmp_dl="$(mktemp -d)"
  trap 'rm -rf "$tmp_dl"' RETURN
  echo "Downloading official EasyTier v2.6.4 ARM64..."
  curl -sSL -o "$tmp_dl/et.zip" \
    "https://github.com/EasyTier/EasyTier/releases/download/v2.6.4/easytier-linux-aarch64-v2.6.4.zip"
  unzip -q "$tmp_dl/et.zip" -d "$tmp_dl/et"
  cp "$tmp_dl/et/easytier-linux-aarch64/easytier-core" "$LIB_CACHE/libeasytier.so"
  cp "$tmp_dl/et/easytier-linux-aarch64/easytier-cli" "$LIB_CACHE/libeasytiercli.so"

  echo "Downloading official hev-socks5-tunnel (sockstun v9.0) ARM64..."
  curl -sSL -o "$tmp_dl/sockstun.apk" \
    "https://github.com/heiher/sockstun/releases/download/9.0/hev.sockstun-9.0-release.apk"
  unzip -p "$tmp_dl/sockstun.apk" lib/arm64-v8a/libhev-socks5-tunnel.so > "$LIB_CACHE/libhev-socks5-tunnel.so"
}

ensure_libs

T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/classes" "$T/dex" "$T/lib/arm64-v8a"
for f in libeasytier.so libeasytiercli.so libhev-socks5-tunnel.so; do
  chmod 755 "$LIB_CACHE/$f"
  cp "$LIB_CACHE/$f" "$T/lib/arm64-v8a/$f"
done

"$BUILD_TOOLS/aapt2" compile --dir res -o "$T/res.zip"
"$BUILD_TOOLS/aapt2" link --min-sdk-version 26 --target-sdk-version 30 \
  --version-code "$VERSION_CODE" --version-name "$VERSION_NAME" \
  -I "$ANDROID_JAR" --manifest AndroidManifest.xml -o "$T/base.apk" "$T/res.zip"

javac -encoding UTF-8 --release 8 -classpath "$ANDROID_JAR" -d "$T/classes" \
  src/top/lanagent/homeagent/*.java src/hev/sockstun/*.java
jar cf "$T/classes.jar" -C "$T/classes" .
java -cp "$BUILD_TOOLS/lib/d8.jar" com.android.tools.r8.D8 --min-api 26 --lib "$ANDROID_JAR" \
  --output "$T/dex" "$T/classes.jar"
jar uf "$T/base.apk" -C "$T/dex" . -C "$T" lib
"$BUILD_TOOLS/zipalign" -f 4 "$T/base.apk" "$T/aligned.apk"

if [[ -n "${HOME_AGENT_KEYSTORE:-}" && -f "${HOME_AGENT_KEYSTORE}" ]]; then
  ks_args=(--ks "$HOME_AGENT_KEYSTORE" --ks-pass "${HOME_AGENT_KEYSTORE_PASS:-env:HOME_AGENT_KEYSTORE_PASS}")
  [[ -n "${HOME_AGENT_KEY_ALIAS:-}" ]] && ks_args+=(--ks-key-alias "$HOME_AGENT_KEY_ALIAS")
  [[ -n "${HOME_AGENT_KEY_PASS:-}" ]] && ks_args+=(--key-pass "$HOME_AGENT_KEY_PASS")
  java -jar "$BUILD_TOOLS/lib/apksigner.jar" sign "${ks_args[@]}" --out "$T/signed.apk" "$T/aligned.apk"
else
  debug_ks="$HOME/.android/debug.keystore"
  if [[ ! -f "$debug_ks" ]]; then
    mkdir -p "$HOME/.android"
    keytool -genkeypair -v -keystore "$debug_ks" -storepass android \
      -alias androiddebugkey -keypass android -keyalg RSA -keysize 2048 \
      -validity 10000 -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1
  fi
  java -jar "$BUILD_TOOLS/lib/apksigner.jar" sign --ks "$debug_ks" --ks-pass pass:android \
    --out "$T/signed.apk" "$T/aligned.apk"
fi

java -jar "$BUILD_TOOLS/lib/apksigner.jar" verify --verbose "$T/signed.apk"
"$BUILD_TOOLS/zipalign" -c 4 "$T/signed.apk"
cp "$T/signed.apk" "$OUT_APK"
(cd "$OUT_DIR" && calc_sha256 "$(basename "$OUT_APK")" > SHA256SUMS.txt)
cat "$OUT_DIR/SHA256SUMS.txt"
ls -lh "$OUT_APK"
