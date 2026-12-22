//! Isolated VST3 bundle preflight scanner helper (`com.soundzero.vst3-scanner`).
//!
//! Split out of `SoundZero` (`com.soundzero.app`) so `driver_security.c`'s `AppRequirement.txt`
//! rejects this helper if a malicious or buggy third-party VST3 attempts to attach to the HAL
//! driver during `dlopen`/init (Invariant I7 & I8).

use std::env;
use std::ffi::c_uint;
use std::path::Path;
use std::process::ExitCode;
use sz_host::scanner::{scan_vst3_bundle_in_process, validate_vst3_bundle_path};

/// Longer than any limit the caller sets, so it only matters once the caller is gone.
const LIFETIME_SECONDS: c_uint = 40;

unsafe extern "C" {
    fn alarm(seconds: c_uint) -> c_uint;
}

fn main() -> ExitCode {
    // The app may quit while a plug-in hangs in here. The kernel then ends this process.
    unsafe { alarm(LIFETIME_SECONDS) };
    let args: Vec<String> = env::args().skip(1).collect();
    let path_arg = match args.as_slice() {
        [flag, path] if flag == "--sz-scan-vst3" => path.as_str(),
        [path] => path.as_str(),
        _ => return ExitCode::from(2),
    };
    let Ok(canonical) = validate_vst3_bundle_path(Path::new(path_arg)) else {
        return ExitCode::from(4);
    };
    let found = scan_vst3_bundle_in_process(&canonical);
    match serde_json::to_string(&found) {
        Ok(json) => {
            println!("{json}");
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::from(3),
    }
}
