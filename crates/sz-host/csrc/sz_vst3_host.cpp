/*
 * Sound Zero — Native MIT Steinberg VST3 effect host (`pluginterfaces` v3.8.1, zero JUCE).
 * Threading:
 *   - `sz_vst3_scan_bundle`, `sz_vst3_open`, `sz_vst3_get/set_state`, `sz_vst3_close`: Main thread.
 *   - `sz_vst3_process_rt`: Real-time Audio thread (zero heap allocations, zero locks).
 */

#include "sz_plugin_abi.h"

#include <CoreFoundation/CoreFoundation.h>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

#include "pluginterfaces/base/ibstream.h"
#include "pluginterfaces/base/ipluginbase.h"
#include "pluginterfaces/base/ustring.h"
#include "pluginterfaces/gui/iplugview.h"
#include "pluginterfaces/vst/ivstaudioprocessor.h"
#include "pluginterfaces/vst/ivstcomponent.h"
#include "pluginterfaces/vst/ivsteditcontroller.h"
#include "pluginterfaces/vst/ivsthostapplication.h"
#include "pluginterfaces/vst/ivstprocesscontext.h"

using namespace Steinberg;
using namespace Steinberg::Vst;

namespace Steinberg {
namespace Vst {
DEF_CLASS_IID(IComponent)
DEF_CLASS_IID(IAudioProcessor)
DEF_CLASS_IID(IEditController)
DEF_CLASS_IID(IHostApplication)
}  // namespace Vst
}  // namespace Steinberg

namespace {

// Minimal IHostApplication implementation required by FabFilter / DMG VST3 plugins on initialize().
class SzHostApplication final : public IHostApplication {
public:
    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IHostApplication::iid)) {
            *obj = static_cast<IHostApplication *>(this);
            addRef();
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return 1; }
    uint32 PLUGIN_API release() override { return 1; }

    tresult PLUGIN_API getName(String128 name) override {
        UString128("Sound Zero").copyTo(name, 128);
        return kResultOk;
    }
    tresult PLUGIN_API createInstance(TUID, TUID, void **obj) override {
        if (obj) *obj = nullptr;
        return kNotImplemented;
    }
};

SzHostApplication g_host_app;

// Minimal in-memory IBStream for IComponent::getState / setState.
class SzMemoryStream final : public IBStream {
public:
    std::vector<uint8_t> bytes;
    int64 pos = 0;

    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IBStream::iid)) {
            *obj = static_cast<IBStream *>(this);
            addRef();
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return ++refs_; }
    uint32 PLUGIN_API release() override {
        const uint32 r = --refs_;
        if (r == 0) delete this;
        return r;
    }
    tresult PLUGIN_API read(void *buffer, int32 num_bytes, int32 *num_read) override {
        if (!buffer || num_bytes < 0) return kInvalidArgument;
        const int64 avail = static_cast<int64>(bytes.size()) - pos;
        const int32 n = avail > 0 ? static_cast<int32>(avail < num_bytes ? avail : num_bytes) : 0;
        if (n > 0) {
            std::memcpy(buffer, bytes.data() + pos, static_cast<size_t>(n));
            pos += n;
        }
        if (num_read) *num_read = n;
        return kResultOk;
    }
    tresult PLUGIN_API write(void *buffer, int32 num_bytes, int32 *num_written) override {
        if (!buffer || num_bytes < 0) return kInvalidArgument;
        const size_t end = static_cast<size_t>(pos) + static_cast<size_t>(num_bytes);
        if (end > bytes.size()) bytes.resize(end);
        if (num_bytes > 0) {
            std::memcpy(bytes.data() + pos, buffer, static_cast<size_t>(num_bytes));
            pos += num_bytes;
        }
        if (num_written) *num_written = num_bytes;
        return kResultOk;
    }
    tresult PLUGIN_API seek(int64 offset, int32 mode, int64 *result) override {
        int64 next = pos;
        if (mode == kIBSeekSet) next = offset;
        else if (mode == kIBSeekCur) next = pos + offset;
        else if (mode == kIBSeekEnd) next = static_cast<int64>(bytes.size()) + offset;
        else return kInvalidArgument;
        if (next < 0) next = 0;
        pos = next;
        if (result) *result = pos;
        return kResultOk;
    }
    tresult PLUGIN_API tell(int64 *result) override {
        if (result) *result = pos;
        return kResultOk;
    }

private:
    std::atomic<uint32> refs_{1};
};

using BundleEntryFn = bool (*)(CFBundleRef);
using GetFactoryFn = IPluginFactory *(*)();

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
    CFURLRef url = CFURLCreateFromFileSystemRepresentation(
        nullptr, reinterpret_cast<const UInt8 *>(bundle_path),
        static_cast<CFIndex>(std::strlen(bundle_path)), true);
    if (!url) return nullptr;
    CFBundleRef bundle = CFBundleCreate(nullptr, url);
    CFRelease(url);
    if (!bundle) return nullptr;
    if (!CFBundleLoadExecutable(bundle)) {
        CFRelease(bundle);
        return nullptr;
    }
    if (auto entry = reinterpret_cast<BundleEntryFn>(
            CFBundleGetFunctionPointerForName(bundle, CFSTR("bundleEntry")))) {
        (void)entry(bundle);
    }
    auto get_factory = reinterpret_cast<GetFactoryFn>(
        CFBundleGetFunctionPointerForName(bundle, CFSTR("GetPluginFactory")));
    if (!get_factory) {
        CFRelease(bundle);
        return nullptr;
    }
    IPluginFactory *factory = get_factory();
    if (!factory) {
        CFRelease(bundle);
        return nullptr;
    }
    if (out_bundle) *out_bundle = bundle;
    else CFRelease(bundle);
    return factory;
}

}  // namespace

struct sz_vst3_instance {
    CFBundleRef bundle = nullptr;
    IPluginFactory *factory = nullptr;
    IComponent *component = nullptr;
    IAudioProcessor *processor = nullptr;
    IEditController *controller = nullptr;
    bool controller_separate = false;
    void *editor_window = nullptr;
    double sample_rate = 48000.0;
    uint32_t max_frames = 512;
    uint32_t latency_frames = 0;
    int64 sample_pos = 0;
    float *out_l = nullptr;
    float *out_r = nullptr;
    ProcessContext ctx{};
};

extern "C" uint32_t sz_vst3_scan_bundle(const char *bundle_path, sz_plugin_desc_t *out_list,
                                        uint32_t max_count) {
    if (!bundle_path || !out_list || max_count == 0) return 0;
    CFBundleRef bundle = nullptr;
    IPluginFactory *factory = load_factory(bundle_path, &bundle);
    if (!factory) return 0;

    PFactoryInfo finfo{};
    (void)factory->getFactoryInfo(&finfo);
    IPluginFactory2 *factory2 = nullptr;
    (void)factory->queryInterface(IPluginFactory2::iid, reinterpret_cast<void **>(&factory2));

    const int32 n = factory->countClasses();
    uint32_t written = 0;
    for (int32 i = 0; i < n && written < max_count; ++i) {
        PClassInfo ci{};
        if (factory->getClassInfo(i, &ci) != kResultOk) continue;
        if (std::strcmp(ci.category, kVstAudioEffectClass) != 0) continue;

        char vendor[256] = {0};
        std::strncpy(vendor, finfo.vendor, sizeof(vendor) - 1);
        bool is_effect = true;
        if (factory2) {
            PClassInfo2 ci2{};
            if (factory2->getClassInfo2(i, &ci2) == kResultOk) {
                if (ci2.vendor[0] != '\0') std::strncpy(vendor, ci2.vendor, sizeof(vendor) - 1);
                if (std::strstr(ci2.subCategories, "Instrument") != nullptr &&
                    std::strstr(ci2.subCategories, "Fx") == nullptr) {
                    is_effect = false;
                }
            }
        }
        if (!is_effect) continue;

        char hex[33];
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
    if (bundle) CFRelease(bundle);
    return written;
}

extern "C" int32_t sz_vst3_open(const char *bundle_path, const char *tuid_hex, double sample_rate,
                                uint32_t max_frames, sz_vst3_instance_t **out_inst) {
    if (!bundle_path || !tuid_hex || !out_inst || max_frames == 0 || sample_rate <= 0.0) return -1;
    TUID cid{};
    const bool auto_cid =
        (tuid_hex[0] == '\0' || std::strncmp(tuid_hex, "auto", 4) == 0);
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
    if (inst->component->queryInterface(IAudioProcessor::iid,
                                        reinterpret_cast<void **>(&inst->processor)) != kResultOk ||
        !inst->processor) {
        sz_vst3_close(inst);
        return -6;
    }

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
    (void)inst->processor->setProcessing(true);

    inst->out_l = static_cast<float *>(std::calloc(max_frames, sizeof(float)));
    inst->out_r = static_cast<float *>(std::calloc(max_frames, sizeof(float)));
    inst->latency_frames = inst->processor->getLatencySamples();
    inst->ctx.state = ProcessContext::kPlaying | ProcessContext::kTempoValid;
    inst->ctx.sampleRate = sample_rate;
    inst->ctx.tempo = 120.0;

    *out_inst = inst;
    return 0;
}

extern "C" void sz_vst3_process_rt(sz_vst3_instance_t *inst, float *left, float *right,
                                   uint32_t frames) {
    if (!inst || !inst->processor || !left || !right || frames == 0) return;
    const uint32_t n = frames <= inst->max_frames ? frames : inst->max_frames;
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
    data.processContext = &inst->ctx;

    if (inst->processor->process(data) == kResultOk) {
        std::memcpy(left, inst->out_l, static_cast<size_t>(n) * sizeof(float));
        std::memcpy(right, inst->out_r, static_cast<size_t>(n) * sizeof(float));
    }
}

extern "C" uint32_t sz_vst3_latency_frames(const sz_vst3_instance_t *inst) {
    return inst ? inst->latency_frames : 0u;
}

extern "C" bool sz_vst3_get_state(sz_vst3_instance_t *inst, uint8_t **out_data, size_t *out_len) {
    if (!inst || !inst->component || !out_data || !out_len) return false;
    auto *stream = new SzMemoryStream();
    const bool ok = inst->component->getState(stream) == kResultOk && !stream->bytes.empty();
    if (ok) {
        auto *buf = static_cast<uint8_t *>(std::malloc(stream->bytes.size()));
        if (buf) {
            std::memcpy(buf, stream->bytes.data(), stream->bytes.size());
            *out_data = buf;
            *out_len = stream->bytes.size();
            stream->release();
            return true;
        }
    }
    stream->release();
    return false;
}

extern "C" bool sz_vst3_set_state(sz_vst3_instance_t *inst, const uint8_t *data, size_t len) {
    if (!inst || !inst->component || !data || len == 0) return false;
    auto *stream = new SzMemoryStream();
    stream->bytes.assign(data, data + len);
    const bool ok = inst->component->setState(stream) == kResultOk;
    stream->release();
    return ok;
}

extern "C" bool sz_vst3_open_editor(sz_vst3_instance_t *inst, const char *title) {
    if (!inst || !inst->component) return false;
    if (inst->editor_window) {
        sz_ui_close_window(inst->editor_window);
        inst->editor_window = nullptr;
    }
    if (!inst->controller) {
        // Single-component plugins (FabFilter, DMG) implement IEditController directly.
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
                auto *stream = new SzMemoryStream();
                if (inst->component->getState(stream) == kResultOk) {
                    stream->pos = 0;
                    (void)inst->controller->setComponentState(stream);
                }
                stream->release();
            }
        }
    }
    if (!inst->controller) return false;
    IPlugView *view = inst->controller->createView(ViewType::kEditor);
    if (!view) return false;
    inst->editor_window = sz_ui_open_vst3_window(view, title ? title : "VST3 Plug-in");
    if (!inst->editor_window) {
        view->release();
        return false;
    }
    return true;
}

extern "C" void sz_vst3_close_editor(sz_vst3_instance_t *inst) {
    if (!inst || !inst->editor_window) return;
    sz_ui_close_window(inst->editor_window);
    inst->editor_window = nullptr;
}

extern "C" void sz_vst3_close(sz_vst3_instance_t *inst) {
    if (!inst) return;
    sz_vst3_close_editor(inst);
    if (inst->controller) {
        if (inst->controller_separate) (void)inst->controller->terminate();
        inst->controller->release();
        inst->controller = nullptr;
    }
    if (inst->processor) {
        (void)inst->processor->setProcessing(false);
        inst->processor->release();
        inst->processor = nullptr;
    }
    if (inst->component) {
        (void)inst->component->setActive(false);
        (void)inst->component->terminate();
        inst->component->release();
        inst->component = nullptr;
    }
    if (inst->factory) {
        inst->factory->release();
        inst->factory = nullptr;
    }
    if (inst->bundle) {
        CFRelease(inst->bundle);
        inst->bundle = nullptr;
    }
    std::free(inst->out_l);
    std::free(inst->out_r);
    delete inst;
}

extern "C" void sz_vst3_free_bytes(uint8_t *ptr) {
    std::free(ptr);
}
