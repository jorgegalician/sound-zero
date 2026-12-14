/*
 * Sound Zero — per-app level and gain. Each HAL client (one app's audio connection) gets a slot;
 * the IO thread scales that client's buffer by the gain the app set and records its peaks before
 * the HAL mixes clients together.
 * Thread: HAL client calls (`sz_clients_add` / `sz_clients_remove`, under `g_mutex`), the Attach
 * thread (`sz_clients_publish_all`) and the IO thread (`sz_clients_process_output`, lock-free).
 */

#include "driver_internal.h"

#include <stdatomic.h>

typedef struct sz_client_entry {
    _Atomic(uint32_t) client_id; /* 0 = free */
    _Atomic(int32_t) pid;
    _Atomic(uint32_t) generation;
} sz_client_entry_t;

static sz_client_entry_t g_clients[SZ_MAX_CLIENTS];
static uint32_t g_client_generation = 0; /* guarded by g_mutex */

/* Copies entry `i`'s identity into the shared block (never the app-owned gain fields). */
static void publish_slot(sz_shared_block_t *blk, uint32_t i) {
    sz_client_slot_t *s = &blk->clients[i];
    atomic_store((_Atomic uint32_t *)&s->client_id, 0);
    atomic_store((_Atomic uint32_t *)&s->current_gain_bits, 0);
    atomic_store_explicit((_Atomic uint32_t *)&s->generation,
                          atomic_load(&g_clients[i].generation), memory_order_relaxed);
    atomic_store_explicit((_Atomic int32_t *)&s->pid, atomic_load(&g_clients[i].pid),
                          memory_order_relaxed);
    atomic_store_explicit((_Atomic uint32_t *)&s->client_id,
                          atomic_load(&g_clients[i].client_id), memory_order_release);
}

static void publish(uint32_t i) {
    uint32_t slot = 0;
    sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
    if (!blk) return;
    publish_slot(blk, i);
    sz_block_release(&g_blocks, slot);
}

void sz_clients_publish_all(sz_shared_block_t *blk) {
    for (uint32_t i = 0; blk && i < SZ_MAX_CLIENTS; ++i) publish_slot(blk, i);
}

/* Past `SZ_MAX_CLIENTS` a client still plays, at unity and unmetered. */
OSStatus sz_clients_add(AudioObjectID dev, const AudioServerPlugInClientInfo *ci) {
    if (dev != SZ_OBJ_DEVICE) return kAudioHardwareBadObjectError;
    if (!ci || ci->mClientID == 0) return kAudioHardwareNoError;
    pthread_mutex_lock(&g_mutex);
    uint32_t i = 0;
    while (i < SZ_MAX_CLIENTS && atomic_load(&g_clients[i].client_id) != 0) i += 1;
    if (i < SZ_MAX_CLIENTS) {
        atomic_store(&g_clients[i].pid, ci->mProcessID);
        atomic_store(&g_clients[i].generation, ++g_client_generation);
        atomic_store_explicit(&g_clients[i].client_id, ci->mClientID, memory_order_release);
    }
    pthread_mutex_unlock(&g_mutex);
    if (i < SZ_MAX_CLIENTS) publish(i);
    return kAudioHardwareNoError;
}

OSStatus sz_clients_remove(AudioObjectID dev, const AudioServerPlugInClientInfo *ci) {
    if (dev != SZ_OBJ_DEVICE) return kAudioHardwareBadObjectError;
    if (!ci || ci->mClientID == 0) return kAudioHardwareNoError;
    pthread_mutex_lock(&g_mutex);
    uint32_t i = 0;
    while (i < SZ_MAX_CLIENTS && atomic_load(&g_clients[i].client_id) != ci->mClientID) i += 1;
    if (i < SZ_MAX_CLIENTS) {
        atomic_store(&g_clients[i].client_id, 0u);
        atomic_store(&g_clients[i].generation, ++g_client_generation);
    }
    pthread_mutex_unlock(&g_mutex);
    if (i < SZ_MAX_CLIENTS) publish(i);
    return kAudioHardwareNoError;
}

void sz_clients_process_output(UInt32 client_id, float *interleaved_stereo, UInt32 frames) {
    for (uint32_t i = 0; i < SZ_MAX_CLIENTS; ++i) {
        if (atomic_load_explicit(&g_clients[i].client_id, memory_order_relaxed) != client_id) continue;
        atomic_thread_fence(memory_order_acquire);
        uint32_t slot = 0;
        sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
        if (blk) {
            sz_client_apply(&blk->clients[i],
                            atomic_load_explicit(&g_clients[i].generation, memory_order_relaxed),
                            interleaved_stereo, frames, atomic_load((_Atomic uint32_t *)&blk->app.protect_clients));
            sz_block_release(&g_blocks, slot);
        }
        return;
    }
}
