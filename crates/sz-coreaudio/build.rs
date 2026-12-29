fn main() {
    println!("cargo:rerun-if-changed=csrc/sz_ca_bridge.h");
    println!("cargo:rerun-if-changed=csrc/sz_mach_link.c");
    println!("cargo:rerun-if-changed=csrc/sz_ca_devices.c");
    println!("cargo:rerun-if-changed=csrc/sz_ca_listeners.c");
    println!("cargo:rerun-if-changed=csrc/sz_ca_engine.c");
    println!("cargo:rerun-if-changed=csrc/sz_ca_ring.h");
    println!("cargo:rerun-if-changed=csrc/sz_ca_inputs.h");
    println!("cargo:rerun-if-changed=csrc/sz_ca_incidents.h");
    println!("cargo:rerun-if-changed=csrc/sz_ca_resample.h");
    println!("cargo:rerun-if-changed=csrc/sz_ca_mic.h");
    println!("cargo:rerun-if-changed=csrc/sz_ca_mic.c");
    println!("cargo:rerun-if-changed=csrc/sz_ca_volume.c");
    println!("cargo:rerun-if-changed=csrc/sz_ca_clients.c");
    println!("cargo:rerun-if-changed=../../driver/include/sz_shared_layout.h");

    cc::Build::new()
        .file("csrc/sz_mach_link.c")
        .file("csrc/sz_ca_devices.c")
        .file("csrc/sz_ca_listeners.c")
        .file("csrc/sz_ca_engine.c")
        .file("csrc/sz_ca_volume.c")
        .file("csrc/sz_ca_mic.c")
        .file("csrc/sz_ca_clients.c")
        .include("csrc")
        .include("../../driver/include")
        .std("c11")
        .flag("-mmacosx-version-min=15.0")
        .flag("-Wall")
        .flag("-Wextra")
        .flag("-Werror")
        .compile("sz_ca_bridge");

    println!("cargo:rustc-link-lib=framework=CoreAudio");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    println!("cargo:rustc-link-lib=framework=CoreServices");
}
