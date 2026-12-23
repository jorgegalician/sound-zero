#!/usr/bin/env bash
# Builds the fake VST3 plug-in and runs the production host against it (D36).
set -euo pipefail
cd "$(dirname "$0")/../../../.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
sdk=third_party/vst3/pluginterfaces/base
flags=(-std=c++17 -Wall -Wextra -Werror -Wno-unused-parameter -isystem third_party/vst3
    -I crates/sz-host/csrc -fsanitize=address,undefined -fno-sanitize-recover=all -framework CoreFoundation)
mkdir -p "$work/Fake.vst3/Contents/MacOS"
cat > "$work/Fake.vst3/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Fake</string>
<key>CFBundleIdentifier</key><string>com.soundzero.test.fake-vst3</string>
<key>CFBundlePackageType</key><string>BNDL</string>
</dict></plist>
P
clang++ "${flags[@]}" -bundle -fvisibility=hidden crates/sz-host/tests/fake_vst3/fake_vst3.cpp \
    "$sdk/funknown.cpp" "$sdk/coreiids.cpp" -o "$work/Fake.vst3/Contents/MacOS/Fake"
clang++ "${flags[@]}" crates/sz-host/tests/fake_vst3/test_vst3_host.cpp crates/sz-host/csrc/sz_vst3_host.cpp \
    crates/sz-host/csrc/sz_vst3_params.cpp "$sdk/funknown.cpp" "$sdk/coreiids.cpp" \
    "$sdk/conststringtable.cpp" "$sdk/ustring.cpp" -o "$work/test"
"$work/test" "$work/Fake.vst3"
