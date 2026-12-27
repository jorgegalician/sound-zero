#!/usr/bin/env bash
# Creates the self-signed "Sound Zero" code signing certificate in the login Keychain (D49). Run it once
# per Mac that builds releases. To use the same certificate on another Mac, import the backup instead.
#
# Usage: ./tools/build/create-certificate.sh
set -euo pipefail

NAME="Sound Zero"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"
if security find-certificate -c "$NAME" "$KEYCHAIN" >/dev/null 2>&1; then
    echo "The login Keychain already has a '$NAME' certificate." >&2
    exit 1
fi

umask 077
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
cat > "$WORK/certificate.cnf" << EOF
[req]
distinguished_name = subject
x509_extensions = extensions
prompt = no
[subject]
CN = $NAME
[extensions]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
EOF
# The system openssl writes a format that `security import` can read. Homebrew's does not.
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 7300 -config "$WORK/certificate.cnf" \
    -keyout "$WORK/key.pem" -out "$WORK/certificate.pem" 2>/dev/null
PASS="$(/usr/bin/openssl rand -hex 16)"
/usr/bin/openssl pkcs12 -export -inkey "$WORK/key.pem" -in "$WORK/certificate.pem" -name "$NAME" \
    -out "$WORK/identity.p12" -passout "pass:$PASS"
security import "$WORK/identity.p12" -k "$KEYCHAIN" -P "$PASS" -T /usr/bin/codesign >/dev/null
echo "Created the '$NAME' certificate. macOS may ask once to let codesign use its key: choose Always Allow."
echo "Back it up as docs/RELEASING.md describes."
