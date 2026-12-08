fn main() {
    println!("cargo:rerun-if-changed=csrc/sz_plugin_abi.h");
    println!("cargo:rerun-if-changed=csrc/sz_au_host.c");
    println!("cargo:rerun-if-changed=csrc/sz_vst3_host.cpp");

    // 1. Native macOS Audio Unit host (C11, AudioToolbox)
    cc::Build::new()
        .file("csrc/sz_au_host.c")
        .include("csrc")
        .std("c11")
        .flag("-Wall")
        .flag("-Wextra")
        .flag("-Werror")
        .compile("sz_au_host");

    // 2. Native MIT Steinberg VST3 host (C++17, pluginterfaces v3.8.1)
    cc::Build::new()
        .cpp(true)
        .file("csrc/sz_vst3_host.cpp")
        .file("../../third_party/vst3/pluginterfaces/base/funknown.cpp")
        .file("../../third_party/vst3/pluginterfaces/base/coreiids.cpp")
        .file("../../third_party/vst3/pluginterfaces/base/conststringtable.cpp")
        .file("../../third_party/vst3/pluginterfaces/base/ustring.cpp")
        .include("csrc")
        .include("../../third_party/vst3")
        .std("c++17")
        .flag("-Wall")
        .flag("-Wextra")
        .flag("-Wno-unused-parameter")
        .compile("sz_vst3_host");

    println!("cargo:rustc-link-lib=framework=AudioToolbox");
    println!("cargo:rustc-link-lib=framework=CoreAudio");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
}
