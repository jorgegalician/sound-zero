"""Publish an already pushed main commit. All GitHub writes happen in publish()."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET
from pathlib import Path

REPO = "jorgegalician/sound-zero"
URL = f"https://github.com/{REPO}"
FEED = URL + "/releases/latest/download/appcast.xml"
NS = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
SUCCESS = "ALL SOUND-ZERO GATES PASSED."


def require(condition: object, message: str) -> None:
    if not condition:
        raise ValueError(message)


def output(*cmd: str | Path) -> str:
    return subprocess.check_output(cmd, text=True).strip()


def gh(*args: str | Path) -> str:
    return output("gh", "release", *args, "--repo", REPO)


def version(value: str) -> tuple[int, ...]:
    require(re.fullmatch(r"(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}", value, re.ASCII),
            f"Expected patch, minor, major or X.Y.Z, got {value!r}")
    return tuple(map(int, value.split(".")))


def bump(current: str | None, request: str) -> str:
    """`current` is None before the first release, which needs an explicit version."""
    if current is None:
        version(request)
        return request
    major, minor, patch = version(current)
    result = {"patch": f"{major}.{minor}.{patch + 1}", "minor": f"{major}.{minor + 1}.0",
              "major": f"{major + 1}.0.0"}.get(request, request)
    require(version(result) > version(current), f"Version must exceed {current}")
    return result


def digest(path: Path) -> str:
    with path.open("rb") as file:
        return "sha256:" + hashlib.file_digest(file, "sha256").hexdigest()


def download(url: str, path: Path) -> None:
    subprocess.run(["curl", "-fsSL", "--proto", "=https", "--retry", "2",
                    "--max-time", "180", url, "-o", path], check=True)


def latest() -> dict | None:
    """The live release, or None before the first one."""
    if not json.loads(gh("list", "--exclude-drafts", "--limit", "1", "--json", "tagName")):
        return None
    return json.loads(gh("view", "--json", "tagName,assets"))


def latest_tag() -> str | None:
    live = latest()
    return live and live["tagName"]


def feed_version(xml, tag: str) -> str:
    channel = ET.parse(xml).getroot().find("channel")
    require(channel.findtext(NS + "bundleIdentifier") == "com.soundzero.app", "Unexpected appcast identity")
    item, = channel.findall("item")
    current = item.findtext(NS + "shortVersionString")
    require("v" + current == tag, "Appcast and latest release disagree")
    return current


def preflight(head: str, old_tag: str | None, tag: str, dry: bool) -> str | None:
    """Returns the commit of the previous release."""
    require(output("git", "remote", "get-url", "origin") in
            (URL, URL + ".git", f"git@github.com:{REPO}.git"), "Unexpected origin")
    refs = {ref: sha for sha, ref in (line.split() for line in output(
        "git", "ls-remote", "origin", "refs/heads/main", "refs/tags/v*").splitlines())}
    require(f"refs/tags/{tag}" not in refs, f"{tag} already exists")
    old = None
    if old_tag:
        old = refs.get(f"refs/tags/{old_tag}^{{}}") or refs.get(f"refs/tags/{old_tag}")
        require(old, f"Missing remote tag {old_tag}")
        subprocess.run(["git", "merge-base", "--is-ancestor", old, head], check=True)
    require(output("git", "rev-parse", "HEAD") == head, "HEAD changed during release")
    if not dry:
        require(output("git", "branch", "--show-current") == "main" and
                refs.get("refs/heads/main") == head, "Push and sync main before publishing")
        require(not output("git", "status", "--porcelain", "--untracked-files=all"),
                "Commit or set aside local changes before publishing")
        require(old != head, "No new commits since the last release")
        require(output("gh", "repo", "view", REPO, "--json", "visibility", "--jq", ".visibility") == "PUBLIC",
                f"{REPO} is private, so installed apps could not download the update feed")
    return old


def verify_checkout() -> None:
    with subprocess.Popen(["./tools/gate.sh"], stdout=subprocess.PIPE, text=True) as proc:
        last = ""
        for line in proc.stdout:
            print(line, end="")
            last = line.strip() or last
        require(proc.wait() == 0 and last == SUCCESS, "The verification gate failed")


def check_assets(release: dict, tag: str, head: str, hashes: dict[str, str]) -> None:
    require(release["isDraft"] and release["tagName"] == tag and
            release["targetCommitish"] == head, "Wrong draft or target commit")
    require({a["name"]: a["digest"] for a in release["assets"]} == hashes,
            "Uploaded files differ from local release")


def check_live(tag: str, hashes: dict[str, str], work: Path) -> None:
    """Download what an installed app would, without GitHub credentials."""
    for delay in (0, 2, 5, 10, 20):
        time.sleep(delay)
        try:
            require(latest_tag() == tag, "GitHub latest release has not updated")
            for name, expected in hashes.items():
                url = FEED if name == "appcast.xml" else f"{URL}/releases/download/{tag}/{name}"
                download(url, work / name)
                require(digest(work / name) == expected, f"Public {name} differs")
            return
        except (ValueError, subprocess.CalledProcessError) as error:
            print(error, file=sys.stderr)
    raise ValueError(f"{tag} is published but public verification failed. Inspect it before retrying.")


def publish(head: str, previous: str | None, tag: str, assets: list[Path], notes: Path, work: Path) -> None:
    hashes = {p.name: digest(p) for p in assets}
    preflight(head, previous, tag, False)
    require(latest_tag() == previous, "Latest release changed during build")
    print(gh("create", tag, "--draft", "--target", head, "--title",
             f"Sound Zero {tag[1:]}", "--notes-file", notes, *assets))
    draft = json.loads(gh("view", tag, "--json", "assets,targetCommitish,isDraft,tagName"))
    check_assets(draft, tag, head, hashes)
    preflight(head, previous, tag, False)
    require(latest_tag() == previous, "Latest release changed during upload")
    print(gh("edit", tag, "--draft=false", "--latest"))
    check_live(tag, hashes, work)
    print(f"Published and verified {URL}/releases/tag/{tag}")


def previous_version(work: Path) -> tuple[str | None, str | None]:
    """Tag and version of the live release, after checking that its feed is ours."""
    live = latest()
    if live is None:
        return None, None
    feed = work / "appcast.xml"
    download(FEED, feed)
    require(any(a["name"] == feed.name and a["digest"] == digest(feed) for a in live["assets"]),
            "Public appcast differs from latest release")
    subprocess.run([Path(os.environ["SPARKLE_BIN"]) / "sign_update", "--account",
                    os.environ["SPARKLE_ACCOUNT"], "--verify", feed], check=True)
    return live["tagName"], feed_version(feed, live["tagName"])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, prog="tools/release/publish.sh")
    parser.add_argument("version", help="patch, minor, major or X.Y.Z")
    parser.add_argument("--dry-run", action="store_true", help="Test and sign locally, allow uncommitted changes")
    args = parser.parse_args()
    require(os.environ["RELEASES_URL"] == URL + "/releases", "Unexpected Sparkle destination")
    subprocess.run(["swift", "package", "--package-path", "app", "resolve"], check=True)
    head = output("git", "rev-parse", "HEAD")
    with tempfile.TemporaryDirectory() as temp:
        work = Path(temp).resolve()
        previous, current = previous_version(work)
        new = bump(current, args.version)
        tag = "v" + new
        old = preflight(head, previous, tag, args.dry_run)
        changes = "First release"
        if old:
            changes = output("git", "log", "--no-merges", "--format=- %s", f"{old}..{head}") or f"Updates since {previous}"
        print(f"{previous or 'First release'} → {tag}\n{changes}")
        verify_checkout()
        notes = work / "notes.txt"
        notes.write_text(changes + "\n", encoding="utf-8")
        Path("build").mkdir(exist_ok=True)
        folder = Path(tempfile.mkdtemp(prefix=tag + "-", dir="build")).resolve() / new
        subprocess.run(["./tools/release/release.sh", new, notes, folder], check=True)
        assets = [folder / f"SoundZero-{new}.pkg", folder / "appcast.xml"]
        if args.dry_run:
            print("Dry run complete. No GitHub changes.")
            return
        github_notes = work / "notes.md"
        github_notes.write_text(
            f"[Download Sound Zero {new}]({URL}/releases/download/{tag}/{assets[0].name})\n\n"
            f"## Changes\n\n{changes}\n\n"
            "Requires Apple silicon and macOS 15 or later. "
            f"[Installation]({URL}/blob/{tag}/README.md#install-and-update)\n\n"
            f"Package SHA-256 `{digest(assets[0]).split(':')[1]}`\n", encoding="utf-8")
        publish(head, previous, tag, assets, github_notes, work)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Release stopped: {error}")
