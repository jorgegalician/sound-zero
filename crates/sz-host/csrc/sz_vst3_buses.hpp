#ifndef SOUND_ZERO_VST3_BUSES_HPP
#define SOUND_ZERO_VST3_BUSES_HPP

#include "pluginterfaces/vst/ivstaudioprocessor.h"
#include "pluginterfaces/vst/ivstcomponent.h"
#include "pluginterfaces/vst/vstspeaker.h"

#include <cstdint>
#include <cstring>
#include <vector>

namespace sz_vst3 {

/* Connects our stereo pair to whatever buses a plug-in has (D36). We ask for stereo, but the
 * plug-in decides, and `process` must then receive every bus with the channel count it chose.
 *   Main bus:  stereo -> direct. Mono input -> 0.5 * (L + R). Mono output -> both sides.
 *   Any other channel or bus (sidechain, multi-out): silence in, output discarded.
 * `configure` runs on Main before activation; `begin` on Audio (no allocation). */
class SzBuses {
public:
    /* False when the plug-in has no main audio output. */
    bool configure(Steinberg::Vst::IComponent *component, Steinberg::Vst::IAudioProcessor *processor,
                   uint32_t max_frames) {
        using namespace Steinberg::Vst;
        std::vector<SpeakerArrangement> in = arrangements(component, processor, kInput);
        std::vector<SpeakerArrangement> out = arrangements(component, processor, kOutput);
        if (out.empty()) return false;
        if (!in.empty()) in[0] = SpeakerArr::kStereo;
        out[0] = SpeakerArr::kStereo;
        /* The answer does not matter: a plug-in that refuses may still have adapted. Ask again. */
        (void)processor->setBusArrangements(in.data(), static_cast<Steinberg::int32>(in.size()),
                                            out.data(), static_cast<Steinberg::int32>(out.size()));
        for (std::vector<float> *b : {&mono_in_, &silence_, &out_l_, &out_r_, &discard_})
            b->assign(max_frames, 0.0f);
        in_.build(component, processor, kInput, silence_.data());
        out_.build(component, processor, kOutput, discard_.data());
        return !out_.buses.empty() && out_.buses[0].numChannels > 0;
    }

    void begin(const float *left, const float *right, uint32_t n, Steinberg::Vst::ProcessData &data) {
        std::memset(silence_.data(), 0, n * sizeof(float));
        if (!in_.buses.empty()) {
            const Steinberg::int32 channels = in_.buses[0].numChannels;
            if (channels == 1) {
                for (uint32_t i = 0; i < n; ++i) mono_in_[i] = 0.5f * (left[i] + right[i]);
                in_.pointers[0] = mono_in_.data();
            } else if (channels >= 2) {
                /* The VST3 API has no const buffers; plug-ins must not write to their inputs. */
                in_.pointers[0] = const_cast<float *>(left);
                in_.pointers[1] = const_cast<float *>(right);
            }
        }
        out_.pointers[0] = out_l_.data();
        if (out_.buses[0].numChannels >= 2) out_.pointers[1] = out_r_.data();
        for (auto &bus : out_.buses) bus.silenceFlags = 0;
        data.numInputs = static_cast<Steinberg::int32>(in_.buses.size());
        data.numOutputs = static_cast<Steinberg::int32>(out_.buses.size());
        data.inputs = in_.buses.empty() ? nullptr : in_.buses.data();
        data.outputs = out_.buses.data();
    }

    const float *left() const { return out_l_.data(); }
    const float *right() const {
        return out_.buses[0].numChannels >= 2 ? out_r_.data() : out_l_.data();
    }

private:
    struct Side {
        std::vector<Steinberg::Vst::AudioBusBuffers> buses;
        std::vector<float *> pointers;

        void build(Steinberg::Vst::IComponent *component, Steinberg::Vst::IAudioProcessor *processor,
                   Steinberg::Vst::BusDirection dir, float *unused) {
            using namespace Steinberg::Vst;
            const std::vector<SpeakerArrangement> actual = arrangements(component, processor, dir);
            size_t total = 0;
            for (const SpeakerArrangement a : actual)
                total += static_cast<size_t>(SpeakerArr::getChannelCount(a));
            pointers.assign(total, unused);
            buses.assign(actual.size(), AudioBusBuffers{});
            size_t next = 0;
            for (size_t i = 0; i < actual.size(); ++i) {
                const Steinberg::int32 channels = SpeakerArr::getChannelCount(actual[i]);
                buses[i].numChannels = channels;
                buses[i].channelBuffers32 = pointers.data() + next;
                if (dir == kInput) {
                    /* One bit per channel: everything but the main left and right is silent. */
                    buses[i].silenceFlags = channels >= 64 ? ~0ull : (1ull << channels) - 1;
                    if (i == 0) buses[i].silenceFlags &= ~3ull;
                }
                next += static_cast<size_t>(channels);
                /* Unused buses may be active by default; ours stay off. */
                (void)component->activateBus(kAudio, dir, static_cast<Steinberg::int32>(i), i == 0);
            }
        }
    };

    static std::vector<Steinberg::Vst::SpeakerArrangement> arrangements(
        Steinberg::Vst::IComponent *component, Steinberg::Vst::IAudioProcessor *processor,
        Steinberg::Vst::BusDirection dir) {
        using namespace Steinberg::Vst;
        const Steinberg::int32 count = component->getBusCount(kAudio, dir);
        std::vector<SpeakerArrangement> out;
        for (Steinberg::int32 i = 0; i < count; ++i) {
            SpeakerArrangement a = SpeakerArr::kEmpty;
            if (processor->getBusArrangement(dir, i, a) != Steinberg::kResultOk) {
                BusInfo info{};
                (void)component->getBusInfo(kAudio, dir, i, info);
                const Steinberg::int32 c = info.channelCount;
                a = c <= 0 ? SpeakerArr::kEmpty : c >= 64 ? ~0ull : (1ull << c) - 1;
            }
            out.push_back(a);
        }
        return out;
    }

    Side in_, out_;
    std::vector<float> mono_in_, silence_, out_l_, out_r_, discard_;
};

}  // namespace sz_vst3

#endif /* SOUND_ZERO_VST3_BUSES_HPP */
