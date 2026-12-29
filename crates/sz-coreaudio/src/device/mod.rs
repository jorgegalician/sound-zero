//! `CoreAudio` device enumeration (`csrc/sz_ca_devices.c`): names, channel counts and pair
//! labels, transport and headphone jack, and the device-list change counter.
//! Thread: Main thread.

pub mod transport;
pub mod volume;

use self::transport::{DATA_SOURCE_HEADPHONES, Transport};
use core::ffi::{CStr, c_char};

#[repr(C)]
struct RawDeviceInfo {
    device_id: u32,
    output_channels: u32,
    input_channels: u32,
    nominal_sample_rate: f64,
    is_default_output: u32,
    is_built_in: u32,
    transport: u32,
    data_source: u32,
    uid: [c_char; 256],
    name: [c_char; 256],
}

unsafe extern "C" {
    fn sz_ca_find_device_by_uid(uid: *const core::ffi::c_char) -> u32;
    fn sz_ca_count_stream_channels(
        device_id: u32,
        scope: u32,
        map_out: *mut core::ffi::c_void,
        map_cap: u32,
    ) -> u32;
    fn sz_ca_list_devices(out_list: *mut RawDeviceInfo, max_count: u32) -> u32;
    fn sz_ca_default_input_uid(out_buf: *mut c_char, cap: u32) -> bool;
    fn sz_ca_set_default_input(uid: *const c_char) -> bool;
    fn sz_ca_device_list_generation() -> u64;
    fn sz_ca_device_details_generation() -> u64;
    fn sz_ca_get_channel_name(
        device_id: u32,
        is_input: bool,
        one_based_channel: u32,
        out_buf: *mut c_char,
        cap: u32,
    ) -> bool;
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioDeviceInfo {
    pub device_id: u32,
    pub uid: String,
    pub name: String,
    pub output_channels: u32,
    pub input_channels: u32,
    pub output_pair_names: Vec<String>,
    pub input_pair_names: Vec<String>,
    pub nominal_sample_rate: f64,
    pub is_default_output: bool,
    pub is_built_in: bool,
    /// How the device is connected (built-in, USB, Bluetooth, ...), for the menu-bar icon.
    pub transport: Transport,
    /// The built-in output's headphone jack is the selected data source.
    pub headphones: bool,
    /// `Some` when the device has its own volume the UI may drive (see `volume::HardwareVolume`).
    pub hardware_volume: Option<volume::HardwareVolume>,
    /// `Some` when the device has its own hardware mute control (see `volume::HardwareMute`).
    pub hardware_mute: Option<volume::HardwareMute>,
}

/// Query one output without enumerating every device and channel label.
pub(crate) fn output_for_uid(uid: &str) -> Result<(u32, u32), String> {
    const SCOPE_OUTPUT: u32 = transport::fourcc(*b"outp");
    let c_uid = std::ffi::CString::new(uid).map_err(|_| "invalid device uid".to_owned())?;
    let device_id = unsafe { sz_ca_find_device_by_uid(c_uid.as_ptr()) };
    if device_id == 0 {
        return Err("output device not found".to_owned());
    }
    let channels =
        unsafe { sz_ca_count_stream_channels(device_id, SCOPE_OUTPUT, core::ptr::null_mut(), 0) };
    Ok((device_id, channels))
}

/// The microphone apps get when they do not ask for a particular one.
pub(crate) fn default_input_uid() -> Option<String> {
    let mut buf = [0 as c_char; 256];
    unsafe { sz_ca_default_input_uid(buf.as_mut_ptr(), 256) }.then(|| c_buf_to_string(&buf))
}

/// Does nothing when the device is gone or macOS refuses: the user keeps the input they had.
pub(crate) fn set_default_input(uid: &str) {
    if let Ok(c_uid) = std::ffi::CString::new(uid) {
        unsafe { sz_ca_set_default_input(c_uid.as_ptr()) };
    }
}

fn c_buf_to_string(buf: &[c_char]) -> String {
    let cstr = unsafe { CStr::from_ptr(buf.as_ptr()) };
    cstr.to_string_lossy().into_owned()
}

fn query_pair_names(device_id: u32, is_input: bool, channel_count: u32) -> Vec<String> {
    let pairs = (channel_count / 2).min(16);
    let mut out = Vec::with_capacity(pairs as usize);
    for pair in 0..pairs {
        let l_ch = pair * 2 + 1;
        let r_ch = pair * 2 + 2;
        let mut l_buf = [0 as c_char; 128];
        let mut r_buf = [0 as c_char; 128];
        let has_l =
            unsafe { sz_ca_get_channel_name(device_id, is_input, l_ch, l_buf.as_mut_ptr(), 128) };
        let has_r =
            unsafe { sz_ca_get_channel_name(device_id, is_input, r_ch, r_buf.as_mut_ptr(), 128) };
        let label = match (has_l, has_r) {
            (true, true) => {
                let l = c_buf_to_string(&l_buf).trim().to_owned();
                let r = c_buf_to_string(&r_buf).trim().to_owned();
                format!("{l_ch}/{r_ch} · {l} / {r}")
            }
            (true, false) => format!("{l_ch}/{r_ch} · {}", c_buf_to_string(&l_buf).trim()),
            _ => format!("Ch {l_ch}/{r_ch}"),
        };
        out.push(label);
    }
    out
}

/// Monotonic counter bumped by `CoreAudio` whenever the device list or default output changes.
pub(crate) fn device_list_generation() -> u64 {
    unsafe { sz_ca_device_list_generation() }
}

/// Moves whenever `list_devices()` may return something new: the list, the default output, or a
/// listed device's name, rate, channels, channel names or headphone jack. Callers cache the list
/// and re-enumerate when this changes.
pub fn device_info_generation() -> u64 {
    device_list_generation().wrapping_add(unsafe { sz_ca_device_details_generation() })
}

/// Excludes `Sound Zero` itself.
pub fn list_devices() -> Vec<AudioDeviceInfo> {
    const MAX_DEVICES: usize = 64;
    let mut raw: Vec<RawDeviceInfo> = (0..MAX_DEVICES)
        .map(|_| RawDeviceInfo {
            device_id: 0,
            output_channels: 0,
            input_channels: 0,
            nominal_sample_rate: 0.0,
            is_default_output: 0,
            is_built_in: 0,
            transport: 0,
            data_source: 0,
            uid: [0; 256],
            name: [0; 256],
        })
        .collect();

    #[allow(clippy::cast_possible_truncation)]
    let count = unsafe { sz_ca_list_devices(raw.as_mut_ptr(), MAX_DEVICES as u32) } as usize;
    raw.into_iter()
        .take(count)
        .map(|d| {
            let (hardware_volume, hardware_mute) =
                volume::probe_controls(d.device_id, d.output_channels);
            AudioDeviceInfo {
                device_id: d.device_id,
                uid: c_buf_to_string(&d.uid),
                name: c_buf_to_string(&d.name),
                output_channels: d.output_channels,
                input_channels: d.input_channels,
                output_pair_names: query_pair_names(d.device_id, false, d.output_channels),
                input_pair_names: query_pair_names(d.device_id, true, d.input_channels),
                nominal_sample_rate: d.nominal_sample_rate,
                is_default_output: d.is_default_output != 0,
                is_built_in: d.is_built_in != 0,
                transport: Transport::from_code(d.transport),
                headphones: d.data_source == DATA_SOURCE_HEADPHONES,
                hardware_volume,
                hardware_mute,
            }
        })
        .collect()
}
