/*
 * Sound Zero — Native MIT Steinberg VST3 effect host (`pluginterfaces` v3.8.1, zero JUCE).
 * Threading:
 *   - `sz_vst3_scan_bundle`, `sz_vst3_open`, `sz_vst3_get/set_state`, `sz_vst3_open_editor`,
 *     `sz_vst3_perform_edit`, `sz_vst3_close`: Main thread.
 *   - `sz_vst3_process_rt`: Real-time Audio thread (zero heap allocations, zero locks).
 */

#include "sz_vst3_internal.hpp"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <unordered_map>

using namespace Steinberg;
using namespace Steinberg::Vst;
using namespace sz_vst3;

namespace Steinberg {
namespace Vst {
DEF_CLASS_IID(IComponent)
DEF_CLASS_IID(IAudioProcessor)
DEF_CLASS_IID(IEditController)
DEF_CLASS_IID(IHostApplication)
DEF_CLASS_IID(IComponentHandler)
DEF_CLASS_IID(IParameterChanges)
DEF_CLASS_IID(IParamValueQueue)
DEF_CLASS_IID(IAttributeList)
DEF_CLASS_IID(IMessage)
DEF_CLASS_IID(IConnectionPoint)
}  // namespace Vst
}  // namespace Steinberg

namespace {

SzHostApplication g_host_app;

using BundleEntryFn = bool (*)(CFBundleRef);
using BundleExitFn = bool (*)();
using GetFactoryFn = IPluginFactory *(*)();

std::mutex g_bundle_mu;
std::unordered_map<CFBundleRef, uint32_t> g_bundle_refs;

void bundle_entry_acquire(CFBundleRef bundle) {
    std::lock_guard<std::mutex> lock(g_bundle_mu);
    if (++g_bundle_refs[bundle] == 1) {
        auto entry = reinterpret_cast<BundleEntryFn>(
            CFBundleGetFunctionPointerForName(bundle, CFSTR("bundleEntry")));
        if (entry) (void)entry(bundle);
    }
}

void bundle_exit_release(CFBundleRef bundle) {
    if (!bundle) return;
    BundleExitFn exit_fn = nullptr;
    {
        std::lock_guard<std::mutex> lock(g_bundle_mu);
        auto it = g_bundle_refs.find(bundle);
        if (it != g_bundle_refs.end() && --it->second == 0) {
            g_bundle_refs.erase(it);
            exit_fn = reinterpret_cast<BundleExitFn>(
                CFBundleGetFunctionPointerForName(bundle, CFSTR("bundleExit")));
        }
    }
    if (exit_fn) (void)exit_fn();
    CFRelease(bundle);
}

void tuid_to_hex(const TUID cid, char out[33]) {
    static const char hex[] = "0123456789abcdef";
    for (int i = 0; i < 16; ++i) {
        const auto b = static_cast<uint8_t>(cid[i]);
        out[2 * i] = hex[b >> 4];
        out[2 * i + 1] = hex[b & 0x0F];
    }
    out[32] = '\0';
}

bool hex_to_tuid(const char *hex, TUID out) {
    if (!hex || std::strlen(hex) != 32) return false;
    auto nib = [](char c) -> int {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'a' && c <= 'f') return 10 + (c - 'a');
        if (c >= 'A' && c <= 'F') return 10 + (c - 'A');
        return -1;
    };
    for (int i = 0; i < 16; ++i) {
        const int hi = nib(hex[2 * i]);
        const int lo = nib(hex[2 * i + 1]);
        if (hi < 0 || lo < 0) return false;
        out[i] = static_cast<int8>((hi << 4) | lo);
    }
    return true;
}

IPluginFactory *load_factory(const char *bundle_path, CFBundleRef *out_bundle) {
    CFStringRef cf_path = CFStringCreateWithCString(NULL, bundle_path, kCFStringEncodingUTF8);
    if (!cf_path) return nullptr;
    CFURLRef url = CFURLCreateWithFileSystemPath(NULL, cf_path, kCFURLPOSIXPathStyle, true);
    CFRelease(cf_path);
    if (!url) return nullptr;

    CFBundleRef bundle = CFBundleCreate(NULL, url);
    CFRelease(url);
    if (!bundle) return nullptr;

    if (!CFBundleIsExecutableLoaded(bundle) && !CFBundleLoadExecutable(bundle)) {
        CFRelease(bundle);
        return nullptr;
    }

    bundle_entry_acquire(bundle);

    auto get_factory = reinterpret_cast<GetFactoryFn>(
        CFBundleGetFunctionPointerForName(bundle, CFSTR("GetPluginFactory")));
    if (!get_factory) {
        bundle_exit_release(bundle);
        return nullptr;
    }

    IPluginFactory *factory = get_factory();
    if (!factory) {
        bundle_exit_release(bundle);
        return nullptr;
    }
    *out_bundle = bundle;
    return factory;
}

}  // namespace

static void sync_controller_from_component(sz_vst3_instance_t *inst) {
    if (!inst || !inst->component || !inst->controller) return;
    auto *stream = new SzMemoryStream();
    if (inst->component->getState(stream) == kResultOk && !stream->bytes.empty()) {
        stream->pos = 0;
        (void)inst->controller->setComponentState(stream);
    }
    stream->release();
}

static void attach_controller_and_connections(sz_vst3_instance_t *inst) {
    if (!inst || !inst->component) return;
    if (inst->component->queryInterface(IEditController::iid,
                                        reinterpret_cast<void **>(&inst->controller)) != kResultOk ||
        !inst->controller) {
        TUID ctrl_cid{};
        if (inst->component->getControllerClassId(ctrl_cid) == kResultOk && inst->factory &&
            inst->factory->createInstance(ctrl_cid, IEditController::iid,
                                          reinterpret_cast<void **>(&inst->controller)) ==
                kResultOk &&
            inst->controller) {
            inst->controller_separate = true;
            (void)inst->controller->initialize(&g_host_app);
        }
    }
    if (!inst->controller) return;

    inst->handler = new SzComponentHandler(&inst->param_ring);
    (void)inst->controller->setComponentHandler(inst->handler);

    if (inst->controller_separate) {
        (void)inst->component->queryInterface(IConnectionPoint::iid,
                                              reinterpret_cast<void **>(&inst->comp_cp));
        (void)inst->controller->queryInterface(IConnectionPoint::iid,
                                               reinterpret_cast<void **>(&inst->ctrl_cp));
        if (inst->comp_cp && inst->ctrl_cp) {
            (void)inst->comp_cp->connect(inst->ctrl_cp);
            (void)inst->ctrl_cp->connect(inst->comp_cp);
        }
        sync_controller_from_component(inst);
    }
}

extern "C" uint32_t sz_vst3_scan_bundle(const char *bundle_path, sz_plugin_desc_t *out_list,
                                        uint32_t max_count) {
    if (!bundle_path || !out_list || max_count == 0) return 0;
    CFBundleRef bundle = nullptr;
    IPluginFactory *factory = load_factory(bundle_path, &bundle);
    if (!factory) return 0;

    PFactoryInfo fi{};
    (void)factory->getFactoryInfo(&fi);

    IPluginFactory2 *factory2 = nullptr;
    (void)factory->queryInterface(IPluginFactory2::iid, reinterpret_cast<void **>(&factory2));

    const int32 count = factory->countClasses();
    uint32_t written = 0;
    for (int32 i = 0; i < count && written < max_count; ++i) {
        PClassInfo ci{};
        if (factory->getClassInfo(i, &ci) != kResultOk) continue;
        if (std::strcmp(ci.category, kVstAudioEffectClass) != 0) continue;

        char vendor[256] = {0};
        std::strncpy(vendor, fi.vendor, sizeof(vendor) - 1);
        if (factory2) {
            PClassInfo2 ci2{};
            if (factory2->getClassInfo2(i, &ci2) == kResultOk && ci2.vendor[0] != '\0') {
                std::strncpy(vendor, ci2.vendor, sizeof(vendor) - 1);
            }
        }
        char hex[33] = {0};
        tuid_to_hex(ci.cid, hex);

        sz_plugin_desc_t *d = &out_list[written++];
        std::memset(d, 0, sizeof(*d));
        d->format = SZ_PLUGIN_FORMAT_VST3;
        std::snprintf(d->id, sizeof(d->id), "vst3:%s", hex);
        std::strncpy(d->name, ci.name, sizeof(d->name) - 1);
        std::strncpy(d->vendor, vendor[0] ? vendor : "Unknown", sizeof(d->vendor) - 1);
        std::strncpy(d->bundle_path, bundle_path, sizeof(d->bundle_path) - 1);
    }

    if (factory2) factory2->release();
    factory->release();
    bundle_exit_release(bundle);
    return written;
}

extern "C" int32_t sz_vst3_open(const char *bundle_path, const char *tuid_hex, double sample_rate,
                                uint32_t max_frames, sz_vst3_instance_t **out_inst) {
    if (!bundle_path || !tuid_hex || !out_inst || max_frames == 0 || sample_rate <= 0.0) return -1;
    TUID cid{};
    const bool auto_cid = (tuid_hex[0] == '\0' || std::strncmp(tuid_hex, "auto", 4) == 0);
    if (!auto_cid && !hex_to_tuid(tuid_hex, cid)) return -2;

    auto *inst = new sz_vst3_instance_t();
    inst->sample_rate = sample_rate;
    inst->max_frames = max_frames;
    inst->factory = load_factory(bundle_path, &inst->bundle);
    if (!inst->factory) {
        sz_vst3_close(inst);
        return -3;
    }
    if (auto_cid) {
        bool found = false;
        const int32 count = inst->factory->countClasses();
        for (int32 i = 0; i < count; ++i) {
            PClassInfo ci{};
            if (inst->factory->getClassInfo(i, &ci) == kResultOk &&
                std::strcmp(ci.category, kVstAudioEffectClass) == 0) {
                std::memcpy(cid, ci.cid, sizeof(TUID));
                found = true;
                break;
            }
        }
        if (!found) {
            sz_vst3_close(inst);
            return -2;
        }
    }
    if (inst->factory->createInstance(cid, IComponent::iid,
                                      reinterpret_cast<void **>(&inst->component)) != kResultOk ||
        !inst->component) {
        sz_vst3_close(inst);
        return -4;
    }
    if (inst->component->initialize(&g_host_app) != kResultOk) {
        sz_vst3_close(inst);
        return -5;
    }
    inst->component_initialized = true;
    if (inst->component->queryInterface(IAudioProcessor::iid,
                                        reinterpret_cast<void **>(&inst->processor)) != kResultOk ||
        !inst->processor) {
        sz_vst3_close(inst);
        return -6;
    }

    attach_controller_and_connections(inst);

    SpeakerArrangement stereo = SpeakerArr::kStereo;
    (void)inst->processor->setBusArrangements(&stereo, 1, &stereo, 1);
    (void)inst->component->activateBus(kAudio, kInput, 0, true);
    (void)inst->component->activateBus(kAudio, kOutput, 0, true);

    ProcessSetup setup{};
    setup.processMode = kRealtime;
    setup.symbolicSampleSize = kSample32;
    setup.maxSamplesPerBlock = static_cast<int32>(max_frames);
    setup.sampleRate = sample_rate;
    if (inst->processor->setupProcessing(setup) != kResultOk) {
        sz_vst3_close(inst);
        return -7;
    }
    if (inst->component->setActive(true) != kResultOk) {
        sz_vst3_close(inst);
        return -8;
    }
    inst->component_active = true;
    (void)inst->processor->setProcessing(true);

    inst->out_l = static_cast<float *>(std::calloc(max_frames, sizeof(float)));
    inst->out_r = static_cast<float *>(std::calloc(max_frames, sizeof(float)));
    if (!inst->out_l || !inst->out_r) {
        sz_vst3_close(inst);
        return -9;
    }
    inst->latency_frames = inst->processor->getLatencySamples();
    inst->ctx.state = ProcessContext::kPlaying | ProcessContext::kTempoValid;
    inst->ctx.sampleRate = sample_rate;
    inst->ctx.tempo = 120.0;

    *out_inst = inst;
    return 0;
}

extern "C" bool sz_vst3_process_rt(sz_vst3_instance_t *inst, float *left, float *right,
                                   uint32_t frames) {
    if (!inst || !inst->processor || !inst->out_l || !inst->out_r || !left || !right ||
        frames == 0) {
        return false;
    }
    const uint32_t n = frames <= inst->max_frames ? frames : inst->max_frames;

    inst->in_param_changes.clear();
    inst->out_param_changes.clear();
    SzParamEvent ev{};
    while (inst->param_ring.pop(ev)) {
        int32 q_idx = 0;
        if (IParamValueQueue *q = inst->in_param_changes.addParameterData(ev.id, q_idx)) {
            int32 p_idx = 0;
            (void)q->addPoint(0, ev.value, p_idx);
        }
    }

    float *in_ch[2] = {left, right};
    float *out_ch[2] = {inst->out_l, inst->out_r};

    AudioBusBuffers in_bus{};
    in_bus.numChannels = 2;
    in_bus.channelBuffers32 = in_ch;

    AudioBusBuffers out_bus{};
    out_bus.numChannels = 2;
    out_bus.channelBuffers32 = out_ch;

    inst->ctx.projectTimeSamples = inst->sample_pos;
    inst->sample_pos += static_cast<int64>(n);

    ProcessData data{};
    data.processMode = kRealtime;
    data.symbolicSampleSize = kSample32;
    data.numSamples = static_cast<int32>(n);
    data.numInputs = 1;
    data.numOutputs = 1;
    data.inputs = &in_bus;
    data.outputs = &out_bus;
    data.inputParameterChanges = &inst->in_param_changes;
    data.outputParameterChanges = &inst->out_param_changes;
    data.processContext = &inst->ctx;

    if (inst->processor->process(data) == kResultOk && sz_valid_audio(inst->out_l, inst->out_r, n)) {
        std::memcpy(left, inst->out_l, static_cast<size_t>(n) * sizeof(float));
        std::memcpy(right, inst->out_r, static_cast<size_t>(n) * sizeof(float));
        return true;
    }
    return false;
}

extern "C" void sz_vst3_close(sz_vst3_instance_t *inst) {
    if (!inst) return;
    sz_vst3_close_editor(inst);
    if (inst->comp_cp && inst->ctrl_cp) {
        (void)inst->comp_cp->disconnect(inst->ctrl_cp);
        (void)inst->ctrl_cp->disconnect(inst->comp_cp);
    }
    if (inst->comp_cp) { inst->comp_cp->release(); inst->comp_cp = nullptr; }
    if (inst->ctrl_cp) { inst->ctrl_cp->release(); inst->ctrl_cp = nullptr; }
    if (inst->controller) {
        (void)inst->controller->setComponentHandler(nullptr);
        if (inst->controller_separate) (void)inst->controller->terminate();
        inst->controller->release();
        inst->controller = nullptr;
    }
    if (inst->handler) { inst->handler->detach(); inst->handler->release(); inst->handler = nullptr; }
    if (inst->processor) { (void)inst->processor->setProcessing(false); inst->processor->release(); inst->processor = nullptr; }
    if (inst->component) {
        if (inst->component_active) (void)inst->component->setActive(false);
        if (inst->component_initialized) (void)inst->component->terminate();
        inst->component->release();
        inst->component = nullptr;
    }
    if (inst->factory) { inst->factory->release(); inst->factory = nullptr; }
    if (inst->bundle) { bundle_exit_release(inst->bundle); inst->bundle = nullptr; }
    std::free(inst->out_l);
    std::free(inst->out_r);
    delete inst;
}
