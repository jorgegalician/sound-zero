/*
 * Sound Zero — Native macOS Audio Unit (AU) effect host (`AudioToolbox`, zero JUCE).
 * Threading:
 *   - `sz_au_list_plugins`, `sz_au_open`, `sz_au_get/set_state`, `sz_au_close`: Main thread.
 *   - `sz_au_process_rt`: Real-time Audio thread (zero heap allocations, zero locks).
 */

#include "sz_plugin_abi.h"

#include <AudioToolbox/AudioToolbox.h>
#include <CoreFoundation/CoreFoundation.h>
#include <os/workgroup.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct sz_au_instance {
    AudioUnit unit;
    double sample_rate;
    uint32_t max_frames;
    uint32_t latency_frames;
    uint64_t sample_time;
    const float *cur_in_l;
    const float *cur_in_r;
    uint32_t cur_in_frames;
    float *out_l;
    float *out_r;
    AudioBufferList *abl;
    void *editor_window;
};

static void split_vendor_name(const char *full, char *vendor, size_t vcap, char *name, size_t ncap) {
    const char *sep = strstr(full, ": ");
    if (sep) {
        size_t vlen = (size_t)(sep - full);
        if (vlen >= vcap) vlen = vcap - 1;
        memcpy(vendor, full, vlen);
        vendor[vlen] = '\0';
        strncpy(name, sep + 2, ncap - 1);
        name[ncap - 1] = '\0';
    } else {
        strncpy(vendor, "Unknown", vcap - 1);
        vendor[vcap - 1] = '\0';
        strncpy(name, full, ncap - 1);
        name[ncap - 1] = '\0';
    }
}

static uint32_t list_au_type(OSType component_type, sz_plugin_desc_t *out, uint32_t offset, uint32_t max_count) {
    AudioComponentDescription query = {0};
    query.componentType = component_type;
    AudioComponent comp = NULL;
    uint32_t count = offset;
    while (count < max_count && (comp = AudioComponentFindNext(comp, &query)) != NULL) {
        AudioComponentDescription desc = {0};
        if (AudioComponentGetDescription(comp, &desc) != noErr) continue;

        CFStringRef cf_name = NULL;
        if (AudioComponentCopyName(comp, &cf_name) != noErr || !cf_name) continue;
        char full[512] = {0};
        CFStringGetCString(cf_name, full, (CFIndex)sizeof(full), kCFStringEncodingUTF8);
        CFRelease(cf_name);

        sz_plugin_desc_t *d = &out[count++];
        memset(d, 0, sizeof(*d));
        d->format = SZ_PLUGIN_FORMAT_AU;
        d->au_type = (uint32_t)desc.componentType;
        d->au_subtype = (uint32_t)desc.componentSubType;
        d->au_manufacturer = (uint32_t)desc.componentManufacturer;
        snprintf(d->id, sizeof(d->id), "au:%08x:%08x:%08x", d->au_type, d->au_subtype, d->au_manufacturer);
        split_vendor_name(full, d->vendor, sizeof(d->vendor), d->name, sizeof(d->name));
    }
    return count;
}

uint32_t sz_au_count_plugins(void) {
    AudioComponentDescription q1 = {.componentType = kAudioUnitType_Effect};
    AudioComponentDescription q2 = {.componentType = kAudioUnitType_MusicEffect};
    return (uint32_t)AudioComponentCount(&q1) + (uint32_t)AudioComponentCount(&q2);
}

uint32_t sz_au_list_plugins(sz_plugin_desc_t *out_list, uint32_t max_count) {
    if (!out_list || max_count == 0) return 0;
    uint32_t n = list_au_type(kAudioUnitType_Effect, out_list, 0, max_count);
    n = list_au_type(kAudioUnitType_MusicEffect, out_list, n, max_count);
    return n;
}

static OSStatus au_input_render_cb(void *in_ref_con, AudioUnitRenderActionFlags *io_flags,
                                   const AudioTimeStamp *in_ts, UInt32 in_bus, UInt32 in_frames,
                                   AudioBufferList *io_data) {
    (void)io_flags; (void)in_ts; (void)in_bus;
    const sz_au_instance_t *inst = (const sz_au_instance_t *)in_ref_con;
    if (!inst || !io_data || io_data->mNumberBuffers < 1) {
        return kAudio_ParamError;
    }
    const float *srcs[2] = {inst->cur_in_l, inst->cur_in_r};
    const UInt32 n_bufs = io_data->mNumberBuffers < 2 ? io_data->mNumberBuffers : 2;
    for (UInt32 i = 0; i < n_bufs; ++i) {
        AudioBuffer *buf = &io_data->mBuffers[i];
        if (!buf->mData) {
            return kAudio_ParamError;
        }
        const uint32_t cap_frames = buf->mDataByteSize / (uint32_t)sizeof(float);
        uint32_t req = in_frames;
        if (req > cap_frames) req = cap_frames;
        if (req > inst->max_frames) req = inst->max_frames;
        uint32_t copy_n = req;
        if (copy_n > inst->cur_in_frames) copy_n = inst->cur_in_frames;
        float *dst = (float *)buf->mData;
        if (copy_n > 0 && srcs[i]) {
            memcpy(dst, srcs[i], (size_t)copy_n * sizeof(float));
        } else {
            copy_n = 0;
        }
        if (req > copy_n) {
            memset(dst + copy_n, 0, (size_t)(req - copy_n) * sizeof(float));
        }
        buf->mDataByteSize = req * (UInt32)sizeof(float);
    }
    return noErr;
}

int32_t sz_au_open(uint32_t au_type, uint32_t au_subtype, uint32_t au_manufacturer,
                   double sample_rate, uint32_t max_frames, sz_au_instance_t **out_inst) {
    if (!out_inst || max_frames == 0 || sample_rate <= 0.0) return -1;
    AudioComponentDescription desc = {
        .componentType = (OSType)au_type,
        .componentSubType = (OSType)au_subtype,
        .componentManufacturer = (OSType)au_manufacturer,
    };
    AudioComponent comp = AudioComponentFindNext(NULL, &desc);
    if (!comp) return -2;

    sz_au_instance_t *inst = (sz_au_instance_t *)calloc(1, sizeof(*inst));
    if (!inst) return -3;
    inst->sample_rate = sample_rate;
    inst->max_frames = max_frames;

    if (AudioComponentInstanceNew(comp, &inst->unit) != noErr || !inst->unit) {
        free(inst);
        return -4;
    }

    AudioStreamBasicDescription fmt = {0};
    fmt.mSampleRate = sample_rate;
    fmt.mFormatID = kAudioFormatLinearPCM;
    fmt.mFormatFlags =
        kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked | kAudioFormatFlagIsNonInterleaved;
    fmt.mBytesPerPacket = (UInt32)sizeof(float);
    fmt.mFramesPerPacket = 1;
    fmt.mBytesPerFrame = (UInt32)sizeof(float);
    fmt.mChannelsPerFrame = 2;
    fmt.mBitsPerChannel = 32;

    (void)AudioUnitSetProperty(inst->unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input,
                               0, &fmt, sizeof(fmt));
    (void)AudioUnitSetProperty(inst->unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output,
                               0, &fmt, sizeof(fmt));

    UInt32 max_slice = max_frames;
    (void)AudioUnitSetProperty(inst->unit, kAudioUnitProperty_MaximumFramesPerSlice,
                               kAudioUnitScope_Global, 0, &max_slice, sizeof(max_slice));

    AURenderCallbackStruct cb = {.inputProc = au_input_render_cb, .inputProcRefCon = inst};
    OSStatus st = AudioUnitSetProperty(inst->unit, kAudioUnitProperty_SetRenderCallback,
                                       kAudioUnitScope_Input, 0, &cb, sizeof(cb));
    if (st != noErr) {
        AudioComponentInstanceDispose(inst->unit);
        free(inst);
        return -5;
    }

    inst->out_l = (float *)calloc(max_frames, sizeof(float));
    inst->out_r = (float *)calloc(max_frames, sizeof(float));
    inst->abl = (AudioBufferList *)calloc(1, sizeof(AudioBufferList) + sizeof(AudioBuffer));
    if (!inst->out_l || !inst->out_r || !inst->abl) {
        sz_au_close(inst);
        return -3;
    }

    if (AudioUnitInitialize(inst->unit) != noErr) {
        sz_au_close(inst);
        return -6;
    }

    Float64 latency_sec = 0.0;
    UInt32 lsz = sizeof(latency_sec);
    if (AudioUnitGetProperty(inst->unit, kAudioUnitProperty_Latency, kAudioUnitScope_Global, 0,
                             &latency_sec, &lsz) == noErr &&
        isfinite(latency_sec) && latency_sec > 0.0) {
        inst->latency_frames = (uint32_t)llround(latency_sec * sample_rate);
    }

    *out_inst = inst;
    return 0;
}

void sz_au_process_rt(sz_au_instance_t *inst, float *left, float *right, uint32_t frames) {
    if (!inst || !inst->unit || !left || !right || frames == 0) return;
    const uint32_t n = frames <= inst->max_frames ? frames : inst->max_frames;
    inst->cur_in_l = left;
    inst->cur_in_r = right;
    inst->cur_in_frames = n;

    inst->abl->mNumberBuffers = 2;
    inst->abl->mBuffers[0].mNumberChannels = 1;
    inst->abl->mBuffers[0].mDataByteSize = n * (UInt32)sizeof(float);
    inst->abl->mBuffers[0].mData = inst->out_l;
    inst->abl->mBuffers[1].mNumberChannels = 1;
    inst->abl->mBuffers[1].mDataByteSize = n * (UInt32)sizeof(float);
    inst->abl->mBuffers[1].mData = inst->out_r;

    AudioUnitRenderActionFlags flags = 0;
    AudioTimeStamp ts = {0};
    ts.mFlags = kAudioTimeStampSampleTimeValid;
    ts.mSampleTime = (Float64)inst->sample_time;
    inst->sample_time += (uint64_t)n;

    if (AudioUnitRender(inst->unit, &flags, &ts, 0, n, inst->abl) == noErr) {
        memcpy(left, inst->out_l, (size_t)n * sizeof(float));
        memcpy(right, inst->out_r, (size_t)n * sizeof(float));
    }
    inst->cur_in_l = NULL;
    inst->cur_in_r = NULL;
    inst->cur_in_frames = 0;
}

uint32_t sz_au_latency_frames(const sz_au_instance_t *inst) {
    return inst ? inst->latency_frames : 0u;
}

bool sz_au_get_state(sz_au_instance_t *inst, uint8_t **out_data, size_t *out_len) {
    if (!inst || !inst->unit || !out_data || !out_len) return false;
    CFPropertyListRef plist = NULL;
    UInt32 sz = sizeof(plist);
    if (AudioUnitGetProperty(inst->unit, kAudioUnitProperty_ClassInfo, kAudioUnitScope_Global, 0,
                             &plist, &sz) != noErr ||
        !plist) {
        return false;
    }
    CFDataRef data =
        CFPropertyListCreateData(NULL, plist, kCFPropertyListBinaryFormat_v1_0, 0, NULL);
    CFRelease(plist);
    if (!data) return false;
    const CFIndex len = CFDataGetLength(data);
    uint8_t *buf = (uint8_t *)malloc((size_t)len);
    if (!buf) {
        CFRelease(data);
        return false;
    }
    memcpy(buf, CFDataGetBytePtr(data), (size_t)len);
    CFRelease(data);
    *out_data = buf;
    *out_len = (size_t)len;
    return true;
}

bool sz_au_set_state(sz_au_instance_t *inst, const uint8_t *data, size_t len) {
    if (!inst || !inst->unit || !data || len == 0) return false;
    CFDataRef cf_data = CFDataCreate(NULL, data, (CFIndex)len);
    if (!cf_data) return false;
    CFPropertyListRef plist =
        CFPropertyListCreateWithData(NULL, cf_data, kCFPropertyListImmutable, NULL, NULL);
    CFRelease(cf_data);
    if (!plist) return false;
    const OSStatus st = AudioUnitSetProperty(inst->unit, kAudioUnitProperty_ClassInfo,
                                             kAudioUnitScope_Global, 0, &plist, sizeof(plist));
    CFRelease(plist);
    return st == noErr;
}

bool sz_au_set_param(sz_au_instance_t *inst, uint32_t param_id, float value) {
    if (!inst || !inst->unit) return false;
    return AudioUnitSetParameter(inst->unit, (AudioUnitParameterID)param_id,
                                 kAudioUnitScope_Global, 0, value, 0) == noErr;
}

bool sz_au_set_workgroup(sz_au_instance_t *inst, void *os_workgroup) {
    if (!inst || !inst->unit || !os_workgroup) return false;
    os_workgroup_t wg = (os_workgroup_t)os_workgroup;
    return AudioUnitSetProperty(inst->unit, kAudioOutputUnitProperty_OSWorkgroup,
                                kAudioUnitScope_Global, 0, &wg, sizeof(wg)) == noErr;
}

bool sz_au_open_editor(sz_au_instance_t *inst, const char *title) {
    if (!inst || !inst->unit) return false;
    if (inst->editor_window) {
        sz_ui_close_window(inst->editor_window);
        inst->editor_window = NULL;
    }
    inst->editor_window = sz_ui_open_au_window(inst->unit, title ? title : "Audio Unit");
    return inst->editor_window != NULL;
}

void sz_au_close_editor(sz_au_instance_t *inst) {
    if (!inst || !inst->editor_window) return;
    sz_ui_close_window(inst->editor_window);
    inst->editor_window = NULL;
}

void sz_au_close(sz_au_instance_t *inst) {
    if (!inst) return;
    sz_au_close_editor(inst);
    if (inst->unit) {
        AudioUnitUninitialize(inst->unit);
        AudioComponentInstanceDispose(inst->unit);
        inst->unit = NULL;
    }
    free(inst->out_l);
    free(inst->out_r);
    free(inst->abl);
    free(inst);
}

void sz_au_free_bytes(uint8_t *ptr) {
    free(ptr);
}
