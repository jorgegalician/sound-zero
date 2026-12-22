fn main() {
    println!("cargo:rerun-if-changed=csrc/sz_plugin_abi.h");
    println!("cargo:rerun-if-changed=csrc/sz_au_host.c");
    println!("cargo:rerun-if-changed=csrc/sz_crash_guard.c");
    println!("cargo:rerun-if-changed=csrc/sz_vst3_support.hpp");
    println!("cargo:rerun-if-changed=csrc/sz_vst3_param_edits.hpp");
    println!("cargo:rerun-if-changed=csrc/sz_vst3_buses.hpp");
    println!("cargo:rerun-if-changed=csrc/sz_vst3_state.hpp");
    println!("cargo:rerun-if-changed=csrc/sz_vst3_internal.hpp");
    println!("cargo:rerun-if-changed=csrc/sz_vst3_host.cpp");
    println!("cargo:rerun-if-changed=csrc/sz_vst3_params.cpp");
    println!("cargo:rerun-if-changed=csrc/sz_plugin_ui.mm");

    // 1. Native macOS Audio Unit host + RT crash guard (C11, AudioToolbox)
    cc::Build::new()
        .file("csrc/sz_au_host.c")
        .file("csrc/sz_crash_guard.c")
        .include("csrc")
        .std("c11")
        .flag("-mmacosx-version-min=15.0")
        .flag("-Wall")
        .flag("-Wextra")
        .flag("-Werror")
        .compile("sz_au_host");

    // 2. Native MIT Steinberg VST3 host + AppKit NSWindow UI host (C++17 / ObjC++17)
    cc::Build::new()
        .cpp(true)
        .file("csrc/sz_vst3_host.cpp")
        .file("csrc/sz_vst3_params.cpp")
        .file("csrc/sz_plugin_ui.mm")
        .file("../../third_party/vst3/pluginterfaces/base/funknown.cpp")
        .file("../../third_party/vst3/pluginterfaces/base/coreiids.cpp")
        .file("../../third_party/vst3/pluginterfaces/base/conststringtable.cpp")
        .file("../../third_party/vst3/pluginterfaces/base/ustring.cpp")
        .include("csrc")
        .include("../../third_party/vst3")
        .std("c++17")
        .flag("-mmacosx-version-min=15.0")
        .flag("-fobjc-arc")
        .flag("-Wall")
        .flag("-Wextra")
        .flag("-Wno-unused-parameter")
        .compile("sz_vst3_host");

    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=AudioToolbox");
    println!("cargo:rustc-link-lib=framework=CoreAudio");
    println!("cargo:rustc-link-lib=framework=CoreAudioKit");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
}
