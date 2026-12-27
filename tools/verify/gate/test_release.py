#!/usr/bin/env python3
"""Layer 3: release safety checks. No external writes, no GitHub credentials and no signing key."""

import io
import json
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import MagicMock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "release"))
import appcast
import publish as p


class ReleaseTests(unittest.TestCase):
    def test_versions(self):
        for request, expected in [("patch", "1.9.10"), ("minor", "1.10.0"), ("major", "2.0.0"), ("3.2.1", "3.2.1")]:
            self.assertEqual(p.bump("1.9.9", request), expected)
        for bad in ["1.9.9", "1.8.9", "1.01.0", "1.0", "v2.0.0", "2.0.0-beta", "../release"]:
            with self.assertRaises(ValueError):
                p.bump("1.9.9", bad)
        self.assertEqual(p.bump(None, "1.0.0"), "1.0.0")
        with self.assertRaises(ValueError):
            p.bump(None, "patch")

    def test_feed_offers_the_package(self):
        info = {"CFBundleName": "Sound Zero", "CFBundleIdentifier": "com.soundzero.app", "CFBundleVersion": "61",
                "CFBundleShortVersionString": "1.3.2", "LSMinimumSystemVersion": "15.0", "SUFeedURL": p.FEED}
        with tempfile.TemporaryDirectory() as tmp:
            package, feed = Path(tmp) / "SoundZero-1.3.2.pkg", Path(tmp) / "appcast.xml"
            package.write_bytes(b"package")
            appcast.write_feed(info, package, "c2ln", "- Fix <this> & that\n", feed)
            self.assertEqual(p.feed_version(feed, "v1.3.2"), "1.3.2")
            with self.assertRaises(ValueError):
                p.feed_version(feed, "v1.3.3")
            item = ET.parse(feed).getroot().find("channel/item")
        self.assertEqual(item.findtext(p.NS + "version"), "61")
        self.assertEqual(item.findtext("description"), "- Fix <this> & that\n")
        self.assertEqual(item.find("enclosure").attrib, {
            "url": f"{p.URL}/releases/download/v1.3.2/SoundZero-1.3.2.pkg", "length": "7",
            "type": "application/octet-stream", p.NS + "installationType": "package", p.NS + "edSignature": "c2ln"})

    def test_foreign_feed_is_refused(self):
        xml = f'<rss xmlns:s="{p.NS[1:-1]}"><channel><s:bundleIdentifier>other.app</s:bundleIdentifier></channel></rss>'
        with self.assertRaises(ValueError):
            p.feed_version(io.StringIO(xml), "v1.0.0")

    def test_checkout_guard(self):
        refs = "abc refs/heads/main\nold refs/tags/v1.0.0"
        good = ["main", "", refs, "PUBLIC"]
        for change in [{}, {0: "feature"}, {1: " M app/Package.swift"}, {2: refs.replace("abc", "other")},
                       {2: refs + "\nother refs/tags/v1.0.1"}, {2: refs.replace("old", "abc")}, {3: "PRIVATE"}]:
            branch, status, remote, visibility = [change.get(i, value) for i, value in enumerate(good)]
            answers = [p.URL, remote, "abc", branch, status, visibility]
            with self.subTest(change), patch.object(p, "output", side_effect=answers), patch.object(p.subprocess, "run"):
                if change:
                    self.assertRaises(ValueError, p.preflight, "abc", "v1.0.0", "v1.0.1", False)
                else:
                    self.assertEqual(p.preflight("abc", "v1.0.0", "v1.0.1", False), "old")

    def test_failed_gate_never_publishes(self):
        for status, line in [(0, "PARTIAL"), (1, p.SUCCESS)]:
            proc = MagicMock(stdout=[line])
            proc.wait.return_value = status
            with patch.object(p.subprocess, "Popen") as launch, patch("builtins.print"), self.assertRaises(ValueError):
                launch.return_value.__enter__.return_value = proc
                p.verify_checkout()

    def test_only_matching_draft_can_go_live(self):
        with tempfile.TemporaryDirectory() as tmp:
            file = Path(tmp) / "asset"
            file.write_bytes(b"local")
            draft = {"isDraft": True, "tagName": "v2.0.0", "targetCommitish": "abc",
                     "assets": [{"name": file.name, "digest": p.digest(file)}]}
            for change in [{"assets": []}, {"targetCommitish": "other"}, {"isDraft": False},
                           {"assets": [{"name": file.name, "digest": "corrupt"}]}, {}]:
                with self.subTest(change), \
                     patch.object(p, "gh", side_effect=["draft", json.dumps(draft | change), "live"]) as gh, \
                     patch.object(p, "latest_tag", return_value="v1.0.0"), patch.object(p, "preflight"), \
                     patch.object(p, "check_live") as check, patch("builtins.print"):
                    args = ("abc", "v1.0.0", "v2.0.0", [file], file, Path(tmp))
                    if change:
                        self.assertRaises(ValueError, p.publish, *args)
                        check.assert_not_called()
                    else:
                        p.publish(*args)
                        check.assert_called_once()
                    self.assertEqual([call.args[0] for call in gh.call_args_list],
                                     ["create", "view"] + ([] if change else ["edit"]))


if __name__ == "__main__":
    unittest.main()
