// VST3 parameter edits must all reach the plug-in: bursts larger than one block, edits made while
// the slot is bypassed, and edits racing the Audio thread (D33). Production headers, no plug-in.
#include "sz_vst3_support.hpp"

#include <cassert>
#include <cstdio>
#include <map>
#include <thread>

namespace Steinberg::Vst {
DEF_CLASS_IID(IComponentHandler)
DEF_CLASS_IID(IParameterChanges)
DEF_CLASS_IID(IParamValueQueue)
}  // namespace Steinberg::Vst

using namespace Steinberg;
using namespace Steinberg::Vst;
using namespace sz_vst3;

using Seen = std::map<ParamID, ParamValue>;

// One audio block: what `sz_vst3_process_rt` hands to the plug-in.
static int32 block(SzParamEdits &edits, SzParamChanges &changes, Seen &seen) {
    changes.clear();
    edits.drain(changes);
    for (int32 i = 0; i < changes.getParameterCount(); ++i) {
        IParamValueQueue *q = changes.getParameterData(i);
        int32 offset = 0;
        ParamValue v = 0;
        assert(q->getPoint(q->getPointCount() - 1, offset, v) == kResultOk && offset == 0);
        seen[q->getParameterId()] = v;
    }
    return changes.getParameterCount();
}

int main() {
    auto changes = std::make_unique<SzParamChanges>();
    {
        // A preset load: 3000 parameters, each edited twice, before a single block runs.
        SzParamEdits edits(3000);
        SzComponentHandler handler(&edits);
        for (int pass = 1; pass <= 2; ++pass)
            for (ParamID id = 0; id < 3000; ++id)
                assert(handler.performEdit(id * 7919u, id * pass / 6000.0) == kResultOk);
        Seen seen;
        int blocks = 0;
        while (block(edits, *changes, seen) > 0) ++blocks;
        assert(blocks == (3000 + SzParamChanges::kMaxQueues - 1) / SzParamChanges::kMaxQueues);
        assert(seen.size() == 3000);
        for (ParamID id = 0; id < 3000; ++id) assert(seen[id * 7919u] == id * 2 / 6000.0);

        handler.detach();
        assert(handler.performEdit(1, 0.5) != kResultOk);
    }
    {
        // One parameter automated on every block must not starve the rest.
        SzParamEdits edits(200);
        for (ParamID id = 0; id < 200; ++id) assert(edits.edit(id, 1.0));
        Seen seen;
        for (int i = 0; i < 8; ++i) {
            for (ParamID id = 0; id < 64; ++id) assert(edits.edit(id, 0.5));
            block(edits, *changes, seen);
        }
        assert(seen.size() == 200);
    }
    {
        // More distinct IDs than could be declared is refused, never overwritten.
        SzParamEdits edits(0);
        ParamID id = 0;
        while (edits.edit(id, 0.25)) ++id;
        assert(id == SzParamEdits::kSpareSlots);
    }
    {
        // Racing threads: once an edit has returned, the next block has delivered that value or a
        // newer one. Checked for every edit, so a lost update cannot hide behind a later one.
        SzParamEdits edits(1);
        constexpr int kSteps = 300000;
        std::atomic<int> posted{0};
        std::thread ui([&] {
            for (int step = 1; step <= kSteps; ++step) {
                assert(edits.edit(7, step));
                posted.store(step, std::memory_order_release);
                for (int spin = step % 64; spin > 0; --spin) std::atomic_signal_fence(std::memory_order_seq_cst);
            }
        });
        Seen seen;
        for (int before = 0; before < kSteps;) {
            before = posted.load(std::memory_order_acquire);
            block(edits, *changes, seen);
            assert(before == 0 || seen[7] >= before);
        }
        ui.join();
    }
    std::puts("VST3 parameter edits: bursts, starvation, limits and races all delivered");
    return 0;
}
