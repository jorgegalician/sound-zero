#!/usr/bin/env python3
"""Write the update feed for one signed package. Sparkle's generate_appcast does not support packages.

Usage: appcast.py <Info.plist from the package> <package> <EdDSA signature> <notes.txt> <appcast.xml>
"""

import plistlib
import sys
import xml.etree.ElementTree as ET
from email.utils import formatdate
from pathlib import Path

NS = "http://www.andymatuschak.org/xml-namespaces/sparkle"


def write_feed(info: dict, package: Path, signature: str, notes: str, out: Path) -> None:
    ET.register_namespace("sparkle", NS)
    version = info["CFBundleShortVersionString"]
    releases = info["SUFeedURL"].removesuffix("/latest/download/appcast.xml")
    rss = ET.Element("rss", version="2.0")
    channel = ET.SubElement(rss, "channel")
    ET.SubElement(channel, "title").text = info["CFBundleName"]
    ET.SubElement(channel, f"{{{NS}}}bundleIdentifier").text = info["CFBundleIdentifier"]
    item = ET.SubElement(channel, "item")
    ET.SubElement(item, "title").text = version
    ET.SubElement(item, "pubDate").text = formatdate(usegmt=True)
    ET.SubElement(item, f"{{{NS}}}version").text = info["CFBundleVersion"]
    ET.SubElement(item, f"{{{NS}}}shortVersionString").text = version
    ET.SubElement(item, f"{{{NS}}}minimumSystemVersion").text = info["LSMinimumSystemVersion"]
    ET.SubElement(item, "description", {f"{{{NS}}}format": "plain-text"}).text = notes
    ET.SubElement(item, "enclosure", {
        "url": f"{releases}/download/v{version}/{package.name}",
        "length": str(package.stat().st_size),
        "type": "application/octet-stream",
        f"{{{NS}}}installationType": "package",
        f"{{{NS}}}edSignature": signature,
    })
    ET.indent(rss)
    ET.ElementTree(rss).write(out, encoding="utf-8", xml_declaration=True)


if __name__ == "__main__":
    plist, package, signature, notes, out = sys.argv[1:]
    write_feed(plistlib.loads(Path(plist).read_bytes()), Path(package), signature,
               Path(notes).read_text(encoding="utf-8"), Path(out))
