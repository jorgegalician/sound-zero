#ifndef SOUND_ZERO_VST3_PARAM_EDITS_HPP
#define SOUND_ZERO_VST3_PARAM_EDITS_HPP

#include "pluginterfaces/vst/ivstparameterchanges.h"

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <mutex>
#include <unordered_map>
#include <vector>

namespace sz_vst3 {

struct SzParamEdit {
    Steinberg::Vst::ParamID id = 0;
    Steinberg::Vst::ParamValue value = 0.0;
};

/* Newest unsent value of every edited parameter (D33). A slot is a mailbox, not a queue: editing a
 * parameter again replaces its value, so a burst of any size keeps the final value of each one.
 * Whatever does not fit in one block, or arrives while the slot is bypassed, waits for the next.
 * Threads: `edit`, `pending` and `discard` on Main; `drain` on Audio (no locks, no allocation). */
class SzParamEdits {
public:
    static constexpr size_t kSpareSlots = 1024; /* parameters a plug-in adds after opening */

    explicit SzParamEdits(size_t param_count)
        : words_((param_count + kSpareSlots + 63) / 64),
          slots_(new Slot[words_ * 64]),
          dirty_(new std::atomic<uint64_t>[words_]) {
        for (size_t w = 0; w < words_; ++w) dirty_[w].store(0, std::memory_order_relaxed);
    }

    /* False only when more distinct parameters were edited than the plug-in could ever declare. */
    bool edit(Steinberg::Vst::ParamID id, Steinberg::Vst::ParamValue value) {
        std::lock_guard<std::mutex> lock(edit_mu_);
        const auto found = index_.find(id);
        const size_t i = found != index_.end() ? found->second : index_.size();
        if (found == index_.end()) {
            if (i >= words_ * 64) return false;
            slots_[i].id = id;
            index_.emplace(id, i);
        }
        slots_[i].value.store(value, std::memory_order_relaxed);
        dirty_[i / 64].fetch_or(uint64_t{1} << (i % 64), std::memory_order_release);
        return true;
    }

    /* Edits the plug-in has not received yet (a bypassed plug-in receives none). Not consumed. */
    std::vector<SzParamEdit> pending() {
        std::lock_guard<std::mutex> lock(edit_mu_);
        std::vector<SzParamEdit> out;
        for (size_t i = 0; i < index_.size(); ++i) {
            if (dirty_[i / 64].load(std::memory_order_acquire) & (uint64_t{1} << (i % 64)))
                out.push_back({slots_[i].id, slots_[i].value.load(std::memory_order_relaxed)});
        }
        return out;
    }

    /* Drops them: a newly loaded state replaces everything edited before it. */
    void discard() {
        std::lock_guard<std::mutex> lock(edit_mu_);
        for (size_t w = 0; w < words_; ++w) dirty_[w].store(0, std::memory_order_relaxed);
    }

    /* Moves pending edits into `out` until it is full. Resumes where it stopped, so a parameter
     * edited on every block cannot starve the rest. */
    template <typename Changes>
    void drain(Changes &out) {
        for (size_t n = 0; n < words_; ++n) {
            uint64_t bits = dirty_[cursor_].load(std::memory_order_relaxed);
            while (bits != 0) {
                if (out.full()) return;
                const auto b = static_cast<size_t>(__builtin_ctzll(bits));
                const uint64_t bit = uint64_t{1} << b;
                bits &= ~bit;
                /* Clear before reading: an edit landing in between marks the slot dirty again. */
                dirty_[cursor_].fetch_and(~bit, std::memory_order_acq_rel);
                const Slot &slot = slots_[cursor_ * 64 + b];
                Steinberg::int32 index = 0;
                if (auto *q = out.addParameterData(slot.id, index)) {
                    (void)q->addPoint(0, slot.value.load(std::memory_order_relaxed), index);
                }
            }
            cursor_ = (cursor_ + 1) % words_;
        }
    }

private:
    struct Slot {
        Steinberg::Vst::ParamID id = 0; /* written once, before its first dirty bit */
        std::atomic<Steinberg::Vst::ParamValue> value{0.0};
    };
    static_assert(std::atomic<Steinberg::Vst::ParamValue>::is_always_lock_free);

    size_t words_;
    std::unique_ptr<Slot[]> slots_;
    std::unique_ptr<std::atomic<uint64_t>[]> dirty_;
    size_t cursor_ = 0; /* Audio thread only */
    std::mutex edit_mu_; /* never taken on Audio */
    std::unordered_map<Steinberg::Vst::ParamID, size_t> index_;
};

}  // namespace sz_vst3

#endif /* SOUND_ZERO_VST3_PARAM_EDITS_HPP */
