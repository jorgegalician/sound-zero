# shellcheck shell=bash
# Where updates come from and the key that signs them. Every installed app keeps both values, so
# changing either one cuts the installed apps off from later updates.
RELEASES_URL="https://github.com/jorgegalician/sound-zero/releases"
FEED_URL="$RELEASES_URL/latest/download/appcast.xml"
SPARKLE_ACCOUNT="com.soundzero.app" # Keychain account of the private key
SPARKLE_PUBLIC_KEY="q13dEB4KdC1LZXAKcIcfWjNafbbf9A2JoAhclrhCEz4="
SPARKLE_BIN="$ROOT/app/.build/artifacts/sparkle/Sparkle/bin" # from `swift package resolve`
