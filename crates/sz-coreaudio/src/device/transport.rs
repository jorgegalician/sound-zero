//! How an output device is connected (`kAudioDevicePropertyTransportType`), shared by the
//! hardware-volume policy (`volume`) and the menu-bar device icon (via `sz-ffi`'s tick).
//! Thread: any (pure).

/// Pass-through of `kAudioDeviceTransportType*` / data-source four-char codes.
pub(crate) const fn fourcc(code: [u8; 4]) -> u32 {
    u32::from_be_bytes(code)
}

pub(crate) const TRANSPORT_BUILT_IN: u32 = fourcc(*b"bltn");
pub(crate) const TRANSPORT_BLUETOOTH: u32 = fourcc(*b"blue");
pub(crate) const TRANSPORT_BLUETOOTH_LE: u32 = fourcc(*b"blea");
pub(crate) const TRANSPORT_AIRPLAY: u32 = fourcc(*b"airp");
pub(crate) const TRANSPORT_HDMI: u32 = fourcc(*b"hdmi");
pub(crate) const TRANSPORT_DISPLAY_PORT: u32 = fourcc(*b"dprt");
const TRANSPORT_USB: u32 = fourcc(*b"usb ");
const TRANSPORT_THUNDERBOLT: u32 = fourcc(*b"thun");
const TRANSPORT_PCI: u32 = fourcc(*b"pci ");
const TRANSPORT_FIREWIRE: u32 = fourcc(*b"1394");
const TRANSPORT_AVB: u32 = fourcc(*b"eavb");
const TRANSPORT_AGGREGATE: u32 = fourcc(*b"grup");
const TRANSPORT_VIRTUAL: u32 = fourcc(*b"virt");

/// `kIOAudioOutputPortSubTypeHeadphones`: the built-in output's headphone jack is in use.
pub(crate) const DATA_SOURCE_HEADPHONES: u32 = fourcc(*b"hdpn");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    BuiltIn,
    Usb,
    Bluetooth,
    AirPlay,
    Hdmi,
    DisplayPort,
    Thunderbolt,
    Pci,
    FireWire,
    Avb,
    Aggregate,
    Virtual,
    Unknown,
}

impl Transport {
    pub const fn from_code(code: u32) -> Self {
        match code {
            TRANSPORT_BUILT_IN => Self::BuiltIn,
            TRANSPORT_USB => Self::Usb,
            TRANSPORT_BLUETOOTH | TRANSPORT_BLUETOOTH_LE => Self::Bluetooth,
            TRANSPORT_AIRPLAY => Self::AirPlay,
            TRANSPORT_HDMI => Self::Hdmi,
            TRANSPORT_DISPLAY_PORT => Self::DisplayPort,
            TRANSPORT_THUNDERBOLT => Self::Thunderbolt,
            TRANSPORT_PCI => Self::Pci,
            TRANSPORT_FIREWIRE => Self::FireWire,
            TRANSPORT_AVB => Self::Avb,
            TRANSPORT_AGGREGATE => Self::Aggregate,
            TRANSPORT_VIRTUAL => Self::Virtual,
            _ => Self::Unknown,
        }
    }

    /// Order in which to pick an output nobody chose (lowest first). `None` is never picked: it may
    /// play in another room (`AirPlay`) or nowhere at all (virtual devices, aggregates of them).
    pub(crate) const fn last_resort_rank(self) -> Option<u8> {
        match self {
            Self::BuiltIn => Some(0),
            Self::Usb | Self::Thunderbolt | Self::Pci | Self::FireWire | Self::Avb => Some(1),
            Self::Hdmi | Self::DisplayPort => Some(2),
            Self::Bluetooth => Some(3),
            Self::AirPlay | Self::Aggregate | Self::Virtual | Self::Unknown => None,
        }
    }

    /// Wire name in the tick JSON (`DeviceModel.transport`, `DeviceIconPolicy`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BuiltIn => "builtin",
            Self::Usb => "usb",
            Self::Bluetooth => "bluetooth",
            Self::AirPlay => "airplay",
            Self::Hdmi => "hdmi",
            Self::DisplayPort => "displayport",
            Self::Thunderbolt => "thunderbolt",
            Self::Pci => "pci",
            Self::FireWire => "firewire",
            Self::Avb => "avb",
            Self::Aggregate => "aggregate",
            Self::Virtual => "virtual",
            Self::Unknown => "unknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_codes_map_to_names() {
        assert_eq!(Transport::from_code(TRANSPORT_BUILT_IN).as_str(), "builtin");
        assert_eq!(Transport::from_code(fourcc(*b"usb ")).as_str(), "usb");
        assert_eq!(
            Transport::from_code(TRANSPORT_BLUETOOTH_LE).as_str(),
            "bluetooth"
        );
        assert_eq!(Transport::from_code(TRANSPORT_HDMI).as_str(), "hdmi");
        assert_eq!(
            Transport::from_code(fourcc(*b"thun")).as_str(),
            "thunderbolt"
        );
        assert_eq!(Transport::from_code(fourcc(*b"grup")).as_str(), "aggregate");
    }

    #[test]
    fn unknown_and_zero_codes_are_unknown() {
        assert_eq!(Transport::from_code(0), Transport::Unknown);
        assert_eq!(Transport::from_code(fourcc(*b"zzzz")).as_str(), "unknown");
    }
}
