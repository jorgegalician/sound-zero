// A tiny VST3 effect for `test_vst3_host.cpp`. Two classes share it: "Sidechain" (stereo plus a
// default-active stereo sidechain) and "Mono" (refuses anything but mono). Like common plug-in
// frameworks, `process` outputs silence when the host passes the wrong buses.
//   Parameter 0 "Gain": belongs to the processor and is saved in the component state.
//   Parameter 1 "Page": belongs to the editor and is saved only in the controller state.
#include "pluginterfaces/base/ibstream.h"
#include "pluginterfaces/base/ipluginbase.h"
#include "pluginterfaces/base/ustring.h"
#include "pluginterfaces/vst/ivstaudioprocessor.h"
#include "pluginterfaces/vst/ivstcomponent.h"
#include "pluginterfaces/vst/ivsteditcontroller.h"
#include "pluginterfaces/vst/ivstparameterchanges.h"
#include "pluginterfaces/vst/vstspeaker.h"

#include <CoreFoundation/CoreFoundation.h>
#include <cstring>

namespace Steinberg::Vst {
DEF_CLASS_IID(IComponent)
DEF_CLASS_IID(IAudioProcessor)
DEF_CLASS_IID(IEditController)
}  // namespace Steinberg::Vst

using namespace Steinberg;
using namespace Steinberg::Vst;

static const TUID kIds[3] = {{1}, {2}, {3}};  // Sidechain, Mono, controller

#define FAKE_REFCOUNT                                                  \
    uint32 PLUGIN_API addRef() override { return ++refs_; }            \
    uint32 PLUGIN_API release() override {                             \
        const uint32 r = --refs_;                                      \
        if (r == 0) delete this;                                       \
        return r;                                                      \
    }                                                                  \
    uint32 refs_ = 1;

static tresult load(IBStream *s, double &v) {
    int32 n = 0;
    return s->read(&v, sizeof(v), &n) == kResultOk && n == sizeof(v) ? kResultOk : kResultFalse;
}

class Effect final : public IComponent, public IAudioProcessor {
public:
    explicit Effect(bool mono) : mono_(mono) {}
    virtual ~Effect() = default;
    FAKE_REFCOUNT
    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        *obj = nullptr;
        if (FUnknownPrivate::iidEqual(iid, IComponent::iid)) *obj = static_cast<IComponent *>(this);
        if (FUnknownPrivate::iidEqual(iid, IAudioProcessor::iid))
            *obj = static_cast<IAudioProcessor *>(this);
        if (!*obj) return kNoInterface;
        addRef();
        return kResultOk;
    }
    tresult PLUGIN_API initialize(FUnknown *) override { return kResultOk; }
    tresult PLUGIN_API terminate() override { return kResultOk; }
    tresult PLUGIN_API getControllerClassId(TUID id) override {
        std::memcpy(id, kIds[2], sizeof(TUID));
        return kResultOk;
    }
    tresult PLUGIN_API setIoMode(IoMode) override { return kNotImplemented; }
    int32 PLUGIN_API getBusCount(MediaType t, BusDirection d) override {
        return t != kAudio ? 0 : d == kInput && !mono_ ? 2 : 1;
    }
    tresult PLUGIN_API getBusInfo(MediaType, BusDirection, int32, BusInfo &info) override {
        info.channelCount = mono_ ? 1 : 2;
        return kResultOk;
    }
    tresult PLUGIN_API getRoutingInfo(RoutingInfo &, RoutingInfo &) override { return kNotImplemented; }
    tresult PLUGIN_API activateBus(MediaType, BusDirection d, int32 i, TBool on) override {
        if (d == kInput && i == 1) sidechain_active_ = on;
        return kResultOk;
    }
    tresult PLUGIN_API setActive(TBool) override { return kResultOk; }
    tresult PLUGIN_API setState(IBStream *s) override { return load(s, gain_); }
    tresult PLUGIN_API getState(IBStream *s) override { return s->write(&gain_, sizeof(gain_)); }

    tresult PLUGIN_API setBusArrangements(SpeakerArrangement *in, int32 ins, SpeakerArrangement *out,
                                          int32 outs) override {
        const SpeakerArrangement want = mono_ ? SpeakerArr::kMono : SpeakerArr::kStereo;
        if (ins != getBusCount(kAudio, kInput) || outs != 1) return kResultFalse;
        for (int32 i = 0; i < ins; ++i)
            if (in[i] != want) return kResultFalse;
        return out[0] == want ? kResultOk : kResultFalse;
    }
    tresult PLUGIN_API getBusArrangement(BusDirection, int32, SpeakerArrangement &a) override {
        a = mono_ ? SpeakerArr::kMono : SpeakerArr::kStereo;
        return kResultOk;
    }
    tresult PLUGIN_API canProcessSampleSize(int32) override { return kResultOk; }
    uint32 PLUGIN_API getLatencySamples() override { return 0; }
    tresult PLUGIN_API setupProcessing(ProcessSetup &) override { return kResultOk; }
    tresult PLUGIN_API setProcessing(TBool) override { return kResultOk; }
    uint32 PLUGIN_API getTailSamples() override { return 0; }
    tresult PLUGIN_API process(ProcessData &d) override {
        for (int32 i = 0; i < d.inputParameterChanges->getParameterCount(); ++i) {
            IParamValueQueue *q = d.inputParameterChanges->getParameterData(i);
            int32 offset = 0;
            if (q->getParameterId() == 0) (void)q->getPoint(q->getPointCount() - 1, offset, gain_);
        }
        const int32 channels = mono_ ? 1 : 2;
        bool ok = d.numInputs == getBusCount(kAudio, kInput) && d.numOutputs == 1 && !sidechain_active_;
        for (int32 b = 0; ok && b < d.numInputs; ++b) ok = d.inputs[b].numChannels == channels;
        ok = ok && d.outputs[0].numChannels == channels;
        for (int32 c = 0; c < d.outputs[0].numChannels; ++c) {
            for (int32 i = 0; i < d.numSamples; ++i) {
                float v = 0.0f;
                if (ok) v = d.inputs[0].channelBuffers32[c][i] * static_cast<float>(gain_);
                if (ok && !mono_) v += d.inputs[1].channelBuffers32[c][i];
                d.outputs[0].channelBuffers32[c][i] = v;
            }
        }
        return kResultOk;
    }

private:
    const bool mono_;
    bool sidechain_active_ = !mono_;
    double gain_ = 1.0;
};

class Controller final : public IEditController {
public:
    virtual ~Controller() = default;
    FAKE_REFCOUNT
    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        *obj = FUnknownPrivate::iidEqual(iid, IEditController::iid) ? this : nullptr;
        if (!*obj) return kNoInterface;
        addRef();
        return kResultOk;
    }
    tresult PLUGIN_API initialize(FUnknown *) override { return kResultOk; }
    tresult PLUGIN_API terminate() override { return kResultOk; }
    tresult PLUGIN_API setComponentState(IBStream *s) override { return load(s, values_[0]); }
    tresult PLUGIN_API setState(IBStream *s) override { return load(s, values_[1]); }
    tresult PLUGIN_API getState(IBStream *s) override { return s->write(&values_[1], sizeof(double)); }
    int32 PLUGIN_API getParameterCount() override { return 2; }
    tresult PLUGIN_API getParameterInfo(int32 i, ParameterInfo &info) override {
        info.id = static_cast<ParamID>(i);
        return kResultOk;
    }
    tresult PLUGIN_API getParamStringByValue(ParamID, ParamValue, String128) override { return kNotImplemented; }
    tresult PLUGIN_API getParamValueByString(ParamID, TChar *, ParamValue &) override { return kNotImplemented; }
    ParamValue PLUGIN_API normalizedParamToPlain(ParamID, ParamValue v) override { return v; }
    ParamValue PLUGIN_API plainParamToNormalized(ParamID, ParamValue v) override { return v; }
    ParamValue PLUGIN_API getParamNormalized(ParamID id) override { return id < 2 ? values_[id] : 0; }
    tresult PLUGIN_API setParamNormalized(ParamID id, ParamValue v) override {
        if (id >= 2) return kInvalidArgument;
        values_[id] = v;
        return kResultOk;
    }
    tresult PLUGIN_API setComponentHandler(IComponentHandler *) override { return kResultOk; }
    IPlugView *PLUGIN_API createView(FIDString) override { return nullptr; }

private:
    double values_[2] = {1.0, 0.0};
};

class Factory final : public IPluginFactory {
public:
    tresult PLUGIN_API queryInterface(const TUID, void **obj) override { *obj = nullptr; return kNoInterface; }
    uint32 PLUGIN_API addRef() override { return 1; }
    uint32 PLUGIN_API release() override { return 1; }
    tresult PLUGIN_API getFactoryInfo(PFactoryInfo *) override { return kResultOk; }
    int32 PLUGIN_API countClasses() override { return 0; }  // the test opens by class ID
    tresult PLUGIN_API getClassInfo(int32, PClassInfo *) override { return kInvalidArgument; }
    tresult PLUGIN_API createInstance(FIDString cid, FIDString, void **obj) override {
        *obj = nullptr;
        if (std::memcmp(cid, kIds[0], sizeof(TUID)) == 0) *obj = static_cast<IComponent *>(new Effect(false));
        if (std::memcmp(cid, kIds[1], sizeof(TUID)) == 0) *obj = static_cast<IComponent *>(new Effect(true));
        if (std::memcmp(cid, kIds[2], sizeof(TUID)) == 0) *obj = static_cast<IEditController *>(new Controller());
        return *obj ? kResultOk : kNoInterface;
    }
};

extern "C" __attribute__((visibility("default"))) IPluginFactory *GetPluginFactory() {
    static Factory factory;
    return &factory;
}
