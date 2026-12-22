#ifndef SOUND_ZERO_VST3_INTERNAL_HPP
#define SOUND_ZERO_VST3_INTERNAL_HPP

#include "sz_plugin_abi.h"
#include "sz_vst3_buses.hpp"
#include "sz_vst3_support.hpp"

#include <CoreFoundation/CoreFoundation.h>

#include "pluginterfaces/base/ipluginbase.h"
#include "pluginterfaces/vst/ivstaudioprocessor.h"
#include "pluginterfaces/vst/ivstcomponent.h"
#include "pluginterfaces/vst/ivstprocesscontext.h"

struct sz_vst3_instance {
    CFBundleRef bundle = nullptr;
    Steinberg::IPluginFactory *factory = nullptr;
    Steinberg::Vst::IComponent *component = nullptr;
    Steinberg::Vst::IAudioProcessor *processor = nullptr;
    Steinberg::Vst::IEditController *controller = nullptr;
    Steinberg::Vst::IConnectionPoint *comp_cp = nullptr;
    Steinberg::Vst::IConnectionPoint *ctrl_cp = nullptr;
    sz_vst3::SzComponentHandler *handler = nullptr;
    bool controller_separate = false;
    bool component_initialized = false;
    bool component_active = false;
    void *editor_window = nullptr;
    double sample_rate = 48000.0;
    uint32_t max_frames = 4096;
    mutable std::atomic<uint32_t> latency_frames{0};
    Steinberg::int64 sample_pos = 0;
    sz_vst3::SzBuses buses;
    Steinberg::Vst::ProcessContext ctx{};
    std::unique_ptr<sz_vst3::SzParamEdits> param_edits;
    sz_vst3::SzParamChanges in_param_changes{};
    sz_vst3::SzParamChanges out_param_changes{};
};

#endif /* SOUND_ZERO_VST3_INTERNAL_HPP */
