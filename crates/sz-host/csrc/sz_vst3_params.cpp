/*
 * Sound Zero — VST3 state serialization, parameter inspection/edits, and native editor hosting.
 * Thread: Main thread only.
 */

#include "sz_vst3_internal.hpp"
#include "sz_vst3_state.hpp"

#include <cstdlib>
#include <cstring>

#include "pluginterfaces/gui/iplugview.h"

using namespace Steinberg;
using namespace Steinberg::Vst;
using namespace sz_vst3;

extern "C" uint32_t sz_vst3_latency_frames(const sz_vst3_instance_t *inst) {
    if (!inst || !inst->processor) return 0;
    if (!inst->handler || inst->handler->latency_dirty.exchange(false))
        inst->latency_frames.store(inst->processor->getLatencySamples());
    return inst->latency_frames.load();
}

/* The bytes `source` writes, or none when it has no state. */
template <typename Source>
static std::vector<uint8_t> read_state(Source *source) {
    auto *stream = new SzMemoryStream();
    std::vector<uint8_t> bytes;
    if (source->getState(stream) == kResultOk) bytes = std::move(stream->bytes);
    stream->release();
    return bytes;
}

template <typename Load>
static bool load_state(const std::vector<uint8_t> &bytes, Load load) {
    auto *stream = new SzMemoryStream();
    stream->bytes = bytes;
    const bool ok = load(stream) == kResultOk;
    stream->release();
    return ok;
}

extern "C" bool sz_vst3_get_state(sz_vst3_instance_t *inst, uint8_t **out_data, size_t *out_len) {
    if (!inst || !inst->component || !out_data || !out_len) return false;
    SzSavedState saved;
    /* Before the component: an edit delivered in between is then saved twice, never lost. */
    if (inst->param_edits) saved.edits = inst->param_edits->pending();
    saved.component = read_state(inst->component);
    if (saved.component.empty()) return false;
    /* A plug-in that is its own controller has one `getState` for both. */
    if (inst->controller && inst->controller_separate) saved.controller = read_state(inst->controller);

    const std::vector<uint8_t> bytes = saved.encode();
    auto *buf = static_cast<uint8_t *>(std::malloc(bytes.size()));
    if (!buf) return false;
    std::memcpy(buf, bytes.data(), bytes.size());
    *out_data = buf;
    *out_len = bytes.size();
    return true;
}

extern "C" bool sz_vst3_set_state(sz_vst3_instance_t *inst, const uint8_t *data, size_t len) {
    if (!inst || !inst->component || !data || len == 0) return false;
    SzSavedState saved;
    if (!SzSavedState::decode(data, len, saved)) return false;
    if (inst->param_edits) inst->param_edits->discard();
    if (!load_state(saved.component, [&](IBStream *s) { return inst->component->setState(s); })) {
        return false;
    }
    if (inst->handler) inst->handler->latency_dirty.store(true);
    if (inst->controller) {
        /* Order fixed by the VST3 SDK: the component's state, then the controller's own. */
        (void)load_state(saved.component,
                         [&](IBStream *s) { return inst->controller->setComponentState(s); });
        if (inst->controller_separate && !saved.controller.empty()) {
            (void)load_state(saved.controller,
                             [&](IBStream *s) { return inst->controller->setState(s); });
        }
    }
    for (const SzParamEdit &e : saved.edits) (void)sz_vst3_perform_edit(inst, e.id, e.value);
    return true;
}

extern "C" uint32_t sz_vst3_param_count(const sz_vst3_instance_t *inst) {
    if (!inst || !inst->controller) return 0u;
    const int32 c = inst->controller->getParameterCount();
    return c > 0 ? static_cast<uint32_t>(c) : 0u;
}

extern "C" bool sz_vst3_param_info(const sz_vst3_instance_t *inst, uint32_t index,
                                   uint32_t *out_id, char *out_title, size_t title_cap) {
    if (!inst || !inst->controller || !out_id || !out_title || title_cap == 0) return false;
    ParameterInfo info{};
    if (inst->controller->getParameterInfo(static_cast<int32>(index), info) != kResultOk) {
        return false;
    }
    *out_id = info.id;
    UString128(info.title).toAscii(out_title, static_cast<int32>(title_cap));
    return true;
}

extern "C" bool sz_vst3_perform_edit(sz_vst3_instance_t *inst, uint32_t param_id,
                                     double value_normalized) {
    if (!inst || !inst->controller || !inst->handler) return false;
    (void)inst->controller->setParamNormalized(param_id, value_normalized);
    return inst->handler->performEdit(param_id, value_normalized) == kResultOk;
}

extern "C" bool sz_vst3_open_editor(sz_vst3_instance_t *inst, const char *title) {
    if (!inst || !inst->controller) return false;
    if (inst->editor_window) {
        sz_ui_close_window(inst->editor_window);
        inst->editor_window = nullptr;
    }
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

extern "C" void sz_vst3_free_bytes(uint8_t *ptr) {
    std::free(ptr);
}
