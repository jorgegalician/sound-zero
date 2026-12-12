/*
 * Sound Zero — Unified C ABI for native macOS Audio Unit (`AudioToolbox`)
 * and MIT Steinberg VST3 (`pluginterfaces` v3.8.1) effect hosting.
 */

#ifndef SOUND_ZERO_PLUGIN_ABI_H
#define SOUND_ZERO_PLUGIN_ABI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Reject the entire stereo block before touching either dry channel. */
static inline bool sz_valid_audio(const float *l, const float *r, uint32_t n) {
    for (uint32_t i = 0; i < n; ++i)
        if (!(l[i] >= -64 && l[i] <= 64 && r[i] >= -64 && r[i] <= 64)) return false;
    return true;
}

typedef enum sz_plugin_format {
    SZ_PLUGIN_FORMAT_AU = 0,
    SZ_PLUGIN_FORMAT_VST3 = 1,
} sz_plugin_format_t;

typedef struct sz_plugin_desc {
    uint32_t format;
    uint32_t au_type;
    uint32_t au_subtype;
    uint32_t au_manufacturer;
    char id[256];
    char name[256];
    char vendor[256];
    char bundle_path[512];
} sz_plugin_desc_t;

typedef struct sz_au_instance sz_au_instance_t;
typedef struct sz_vst3_instance sz_vst3_instance_t;

/* --- Native Audio Unit (AU) backend (`sz_au_host.c`) --- */
uint32_t sz_au_count_plugins(void);
uint32_t sz_au_list_plugins(sz_plugin_desc_t *out_list, uint32_t max_count);
int32_t sz_au_open(uint32_t au_type,
                   uint32_t au_subtype,
                   uint32_t au_manufacturer,
                   double sample_rate,
                   uint32_t max_frames,
                   sz_au_instance_t **out_inst);
bool sz_au_process_rt(sz_au_instance_t *inst, float *left, float *right, uint32_t frames);
uint32_t sz_au_latency_frames(const sz_au_instance_t *inst);
bool sz_au_get_state(sz_au_instance_t *inst, uint8_t **out_data, size_t *out_len);
bool sz_au_set_state(sz_au_instance_t *inst, const uint8_t *data, size_t len);
bool sz_au_set_param(sz_au_instance_t *inst, uint32_t param_id, float value);
bool sz_au_open_editor(sz_au_instance_t *inst, const char *title);
void sz_au_close_editor(sz_au_instance_t *inst);
void sz_au_close(sz_au_instance_t *inst);
void sz_au_free_bytes(uint8_t *ptr);

/* --- Native MIT VST3 backend (`sz_vst3_host.cpp`) --- */
uint32_t sz_vst3_scan_bundle(const char *bundle_path, sz_plugin_desc_t *out_list, uint32_t max_count);
int32_t sz_vst3_open(const char *bundle_path,
                     const char *tuid_hex,
                     double sample_rate,
                     uint32_t max_frames,
                     sz_vst3_instance_t **out_inst);
bool sz_vst3_process_rt(sz_vst3_instance_t *inst, float *left, float *right, uint32_t frames);
uint32_t sz_vst3_latency_frames(const sz_vst3_instance_t *inst);
bool sz_vst3_get_state(sz_vst3_instance_t *inst, uint8_t **out_data, size_t *out_len);
bool sz_vst3_set_state(sz_vst3_instance_t *inst, const uint8_t *data, size_t len);
uint32_t sz_vst3_param_count(const sz_vst3_instance_t *inst);
bool sz_vst3_param_info(const sz_vst3_instance_t *inst,
                        uint32_t index,
                        uint32_t *out_id,
                        char *out_title,
                        size_t title_cap);
bool sz_vst3_perform_edit(sz_vst3_instance_t *inst, uint32_t param_id, double value_normalized);
bool sz_vst3_open_editor(sz_vst3_instance_t *inst, const char *title);
void sz_vst3_close_editor(sz_vst3_instance_t *inst);
void sz_vst3_close(sz_vst3_instance_t *inst);
void sz_vst3_free_bytes(uint8_t *ptr);

/* Internal UI hooks (`sz_plugin_ui.mm`). */
void *sz_ui_open_au_window(void *audio_unit, const char *title);
void *sz_ui_open_vst3_window(void *plug_view, const char *title);
void sz_ui_close_window(void *window_handle);

/* Narrow RT crash-attribution guard (`sz_crash_guard.c`). */
void sz_crash_guard_init(const char *sentinel_path);
void sz_crash_guard_set_rt_plugin(const char *plugin_id);

#ifdef __cplusplus
}
#endif

#endif /* SOUND_ZERO_PLUGIN_ABI_H */
