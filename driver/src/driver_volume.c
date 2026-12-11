/*
 * Sound Zero — volume control object so macOS' volume keys and Control Center slider work while
 * Sound Zero is the system output. The value is never applied to audio: the app mirrors it onto
 * the output device's own hardware volume, and mirrors that volume back here.
 * Thread: HAL property threads (`sz_volume_set_prop`) and the Watch thread (`sz_volume_poll_app`).
 */

#include "driver_internal.h"

#include <stdatomic.h>

_Atomic(uint32_t) g_volume_bits = 0x3F800000u; /* 1.0f */
_Atomic(bool) g_volume_settable = false;
_Atomic(uint32_t) g_app_volume_seq = 0; /* last `app.volume_seq` adopted; reset on attach */

static void notify_volume_changed(void) {
    if (!g_host) return;
    const AudioObjectPropertyAddress changed[2] = {
        {kAudioLevelControlPropertyScalarValue, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
        {kAudioLevelControlPropertyDecibelValue, kAudioObjectPropertyScopeGlobal,
         kAudioObjectPropertyElementMain},
    };
    g_host->PropertiesChanged(g_host, SZ_OBJ_VOLUME, 2, changed);
}

OSStatus sz_volume_set_prop(const AudioObjectPropertyAddress *a, UInt32 size, const void *data) {
    const bool is_db = a->mSelector == kAudioLevelControlPropertyDecibelValue;
    if (!is_db && a->mSelector != kAudioLevelControlPropertyScalarValue) {
        return kAudioHardwareUnknownPropertyError;
    }
    if (size != sizeof(Float32) || !data) return kAudioHardwareBadPropertySizeError;
    if (!atomic_load(&g_volume_settable)) return kAudioHardwareIllegalOperationError;
    const Float32 in = *(const Float32 *)data;
    const uint32_t bits = sz_volume_to_bits(is_db ? sz_volume_db_to_scalar(in) : in);
    if (atomic_exchange(&g_volume_bits, bits) == bits) return kAudioHardwareNoError;

    uint32_t slot = 0;
    sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
    if (blk) {
        atomic_store_explicit((_Atomic uint32_t *)&blk->driver.volume_scalar_bits, bits,
                              memory_order_relaxed);
        atomic_fetch_add_explicit((_Atomic uint32_t *)&blk->driver.volume_seq, 1u,
                                  memory_order_release);
        sz_block_release(&g_blocks, slot);
    }
    notify_volume_changed();
    return kAudioHardwareNoError;
}

/* Adopts the device volume (and whether it exists) the app last published. */
void sz_volume_poll_app(const sz_shared_block_t *blk) {
    const uint32_t seq = atomic_load_explicit((const _Atomic uint32_t *)&blk->app.volume_seq,
                                              memory_order_acquire);
    if (seq == atomic_load(&g_app_volume_seq)) return;
    atomic_store(&g_app_volume_seq, seq);
    const bool settable = atomic_load_explicit(
        (const _Atomic uint32_t *)&blk->app.volume_settable, memory_order_relaxed) != 0;
    const bool settable_changed = atomic_exchange(&g_volume_settable, settable) != settable;
    const uint32_t bits = sz_volume_to_bits(sz_volume_from_bits(atomic_load_explicit(
        (const _Atomic uint32_t *)&blk->app.volume_scalar_bits, memory_order_relaxed)));
    const bool val_changed = atomic_exchange(&g_volume_bits, bits) != bits;
    if (val_changed || settable_changed) notify_volume_changed();
}
