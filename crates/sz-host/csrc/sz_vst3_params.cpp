/*
 * Sound Zero — VST3 state serialization, parameter inspection/edits, and native editor hosting.
 * Thread: Main thread only.
 */

#include "sz_vst3_internal.hpp"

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
    if (ok && inst->handler) inst->handler->latency_dirty.store(true);
    if (ok && inst->controller) {
        stream->pos = 0;
        (void)inst->controller->setComponentState(stream);
    }
    stream->release();
    return ok;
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
