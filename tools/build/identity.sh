# shellcheck shell=bash
# Chooses the code signing identity (D49). Sourced by build-app.sh and sign-dev.sh.
#
# choose_identity [name or SHA-1] sets ID_SHA1 and ID_NAME, both empty when nothing matches. The default is
# $SZ_SIGN_ID, then "Developer ID Application", then our own "Sound Zero" certificate
# (create-certificate.sh), then "Apple Development", which puts an email address in the signature.
choose_identity() {
    local wanted="${1:-${SZ_SIGN_ID:-}}" valid all line
    ID_SHA1="" ID_NAME=""
    if [[ "$wanted" == "-" ]]; then return; fi
    valid="$(security find-identity -v -p codesigning 2>/dev/null)"
    # Our own certificate is self-signed, so macOS never lists it as valid. codesign accepts it.
    all="$(security find-identity -p codesigning 2>/dev/null)"
    if [[ -n "$wanted" ]]; then
        line="$(grep -F -- "$wanted" <<<"$valid"$'\n'"$all" | head -1 || true)"
    else
        line="$(grep -F '"Developer ID Application' <<<"$valid" | head -1 || true)"
        line="${line:-$(grep -F '"Sound Zero"' <<<"$all" | head -1 || true)}"
        line="${line:-$(grep -F '"Apple Development' <<<"$valid" | head -1 || true)}"
    fi
    if [[ "$line" =~ ([0-9A-F]{40})\ \"(.*)\" ]]; then
        ID_SHA1="${BASH_REMATCH[1]}"
        # shellcheck disable=SC2034 # read by the scripts that source this file
        ID_NAME="${BASH_REMATCH[2]}"
    elif [[ -n "$wanted" ]]; then
        echo "No code signing identity matches '$wanted'." >&2
        return 1
    fi
}
