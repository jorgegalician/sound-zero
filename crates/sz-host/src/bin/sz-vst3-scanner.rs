//! Isolated VST3 bundle preflight scanner helper (`com.soundzero.vst3-scanner`).
//!
//! Split out of `SoundZero` (`com.soundzero.app`) so `driver_security.c`'s `AppRequirement.txt`
//! rejects this helper if a malicious or buggy third-party VST3 attempts to attach to the HAL
//! driver during `dlopen`/init (Invariant I7 & I8).

use std::env;
use std::path::Path;
use std::process::ExitCode;
use sz_host::scanner::{scan_vst3_bundle_in_process, validate_vst3_bundle_path};

fn main() -> ExitCode {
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
