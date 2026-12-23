"""Generate a disposable software-monitoring fixture from Live's factory empty set."""
import gzip
from pathlib import Path
import sys
import xml.etree.ElementTree as ET


def make_set(factory, destination, direct=False):
    with gzip.open(factory) as f:
        tree = ET.parse(f)
    tracks = tree.findall("./LiveSet/Tracks/AudioTrack")
    if not tracks or tree.find(".//AudioClip") is not None:
        raise ValueError("expected empty Live factory template")
    for track in tracks:
        sequencer = track.find("DeviceChain/MainSequencer")
        for arm in track.iter("IsArmed"):
            arm.set("Value", "false")
        sequencer.find("MonitoringEnum").set("Value", "2")
    track = tracks[0]
    track.find("Name/UserName").set("Value", "SZ probe ADAT 5")
    routing = track.find("DeviceChain/AudioInputRouting")
    routing.find("Target").set("Value", "AudioIn/External/M8")
    routing.find("LowerDisplayString").set("Value", "9")
    track.find("DeviceChain/MainSequencer/MonitoringEnum").set("Value", "0")
    if direct:
        main = tree.find("LiveSet/MainTrack/DeviceChain/AudioOutputRouting")
        main.find("Target").set("Value", "AudioOut/External/S10")
        main.find("LowerDisplayString").set("Value", "11/12")
    with gzip.open(destination, "xb") as f:
        tree.write(f, encoding="utf-8", xml_declaration=True)


if __name__ == "__main__":
    root = Path("/Applications/Ableton Live 12 Suite.app/Contents/App-Resources")
    make_set(root / "Builtin/Templates/DefaultLiveSet.als", Path(sys.argv[1]), "--direct" in sys.argv)
