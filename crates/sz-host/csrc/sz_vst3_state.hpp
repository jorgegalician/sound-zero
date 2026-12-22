#ifndef SOUND_ZERO_VST3_STATE_HPP
#define SOUND_ZERO_VST3_STATE_HPP

#include "sz_vst3_param_edits.hpp"

#include <cstdint>
#include <cstring>
#include <vector>

namespace sz_vst3 {

/* What we save for one VST3 plug-in (D36). A plug-in with only a component state is saved as those
 * bytes alone, which is also what every version before D36 wrote. Otherwise (little-endian):
 *   "SZVST3S1" | u32 component size | u32 controller size | u32 edit count
 *   | component | controller | edits (u32 id, f64 value) */
struct SzSavedState {
    std::vector<uint8_t> component;
    std::vector<uint8_t> controller;
    std::vector<SzParamEdit> edits; /* not yet delivered to the component */

    std::vector<uint8_t> encode() const {
        if (controller.empty() && edits.empty()) return component;
        std::vector<uint8_t> out(kMagic, kMagic + sizeof(kMagic));
        const auto put = [&out](const void *p, size_t n) {
            const auto *b = static_cast<const uint8_t *>(p);
            out.insert(out.end(), b, b + n);
        };
        for (const size_t n : {component.size(), controller.size(), edits.size()}) {
            const auto v = static_cast<uint32_t>(n); /* streams are capped at 64 MiB */
            put(&v, sizeof(v));
        }
        put(component.data(), component.size());
        put(controller.data(), controller.size());
        for (const SzParamEdit &e : edits) {
            put(&e.id, sizeof(e.id));
            put(&e.value, sizeof(e.value));
        }
        return out;
    }

    /* False when the bytes start like ours but do not add up. */
    static bool decode(const uint8_t *data, size_t len, SzSavedState &out) {
        out = SzSavedState{};
        if (len < sizeof(kMagic) || std::memcmp(data, kMagic, sizeof(kMagic)) != 0) {
            out.component.assign(data, data + len);
            return true;
        }
        uint32_t n[3];
        if (len < kHeader) return false;
        std::memcpy(n, data + sizeof(kMagic), sizeof(n));
        if (uint64_t{kHeader} + n[0] + n[1] + uint64_t{n[2]} * kEditBytes != len) return false;
        const uint8_t *p = data + kHeader;
        out.component.assign(p, p + n[0]);
        p += n[0];
        out.controller.assign(p, p + n[1]);
        p += n[1];
        for (uint32_t i = 0; i < n[2]; ++i, p += kEditBytes) {
            SzParamEdit e{};
            std::memcpy(&e.id, p, sizeof(e.id));
            std::memcpy(&e.value, p + sizeof(e.id), sizeof(e.value));
            if (!(e.value >= 0.0 && e.value <= 1.0)) return false;
            out.edits.push_back(e);
        }
        return true;
    }

private:
    static constexpr uint8_t kMagic[8] = {'S', 'Z', 'V', 'S', 'T', '3', 'S', '1'};
    static constexpr size_t kHeader = sizeof(kMagic) + 3 * sizeof(uint32_t);
    static constexpr size_t kEditBytes = sizeof(uint32_t) + sizeof(double);
};

}  // namespace sz_vst3

#endif /* SOUND_ZERO_VST3_STATE_HPP */
