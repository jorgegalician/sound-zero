# Releasing

Run `./tools/release/publish.sh patch` on a clean, pushed `main` to publish the next bug-fix release. Use `minor` for new features, `major` for a breaking change, or a specific higher version such as `1.2.3`. The first release needs a specific version. Running the command authorizes publication. No job runs on push.

The command runs the gate, builds and signs the package and its update feed, uploads both as a draft, compares the uploaded files with the local ones, makes the release public and downloads it again without credentials. The non-merge commit subjects since the last release become the notes on GitHub and in the update window.

**Rehearse without uploading** with `./tools/release/publish.sh --dry-run patch`.

It needs:

- the [gate's tools](../tools/setup.sh), Python 3.11 or later, and a GitHub CLI login that can create releases
- the update signing key, in the login Keychain under the account `com.soundzero.app`
- the "Sound Zero" code signing certificate in the login Keychain (D49). The command refuses an ad-hoc build, because any program could then attach to the driver (I8), and an Apple Development signature, because it shows an email address
- a public repository. Installed apps download the feed without a login, so the command stops while the repository is private

If a check fails, read the printed error and the [release list](https://github.com/jorgegalician/sound-zero/releases). A failed upload may leave a draft. The command never rolls back a public release or replaces a draft. Keep old packages available.

To build a release without publishing it, run `./tools/release/release.sh 1.0.1 notes.txt`. It writes to `build/releases/1.0.1/`.

## The update signing key

Keep a secure copy of the key outside this Mac: `generate_keys --account com.soundzero.app -x <file>` exports it (the tool is in `app/.build/artifacts/sparkle/Sparkle/bin`). Never put it in the repository, the app, a log or a release. Installed apps accept only updates signed with this key, and an update runs as root, so whoever has the key can control those Macs. If it is lost, existing users have to install the next version by hand.

## The code signing certificate

`./tools/build/create-certificate.sh` creates it, once. It is self-signed and its name is only "Sound Zero", so a release shows no personal data. macOS does not trust it as a developer, so people have to approve the first install by hand.

To back it up, open Keychain Access, find "Sound Zero" under **login > My Certificates**, and choose **File > Export Items** to save a `.p12` file with a password. Keep it outside this Mac. Anyone who has it can sign a program that the driver accepts. If it is lost, create a new one. Updates still work, because each one replaces the app and the driver together, but macOS asks again for permissions such as the microphone.

An update installs only over a copy that came from the package. A development copy from `build-app.sh --install` belongs to your user, and Sparkle refuses to run a package from it. Install the package first to test updates. Replacing the package's copy with a development build asks for an administrator password once.
