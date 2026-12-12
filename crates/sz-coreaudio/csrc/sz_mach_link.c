/*
 * Sound Zero — App-side Mach IPC shared-memory attach/detach & pulse thread, plus
 * SIGINT/SIGTERM clean-shutdown flag for CLI runners.
 */

#include "sz_ca_bridge.h"

#include <mach/mach_time.h>
#include <mach/mach_vm.h>
#include <servers/bootstrap.h>
#include <signal.h>
#include <stdlib.h>
#include <unistd.h>

static volatile sig_atomic_t g_stop_requested = 0;

static void handle_stop_signal(int sig) {
    (void)sig;
    g_stop_requested = 1;
}

void sz_ca_install_stop_signals(void) {
    g_stop_requested = 0;
    signal(SIGINT, handle_stop_signal);
    signal(SIGTERM, handle_stop_signal);
}

bool sz_ca_stop_requested(void) {
    return g_stop_requested != 0;
}

static kern_return_t mach_exchange(mach_port_t service,
                                   mach_port_t mem,
                                   uint32_t size,
                                   sz_attach_reply_receive_t *reply,
                                   mach_msg_timeout_t timeout_ms) {
    mach_port_t rp = MACH_PORT_NULL;
    if (mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &rp) != KERN_SUCCESS) {
        return KERN_FAILURE;
    }
    sz_attach_msg_t m = {0};
    m.header.msgh_bits =
        MACH_MSGH_BITS_COMPLEX | MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND_ONCE);
    m.header.msgh_size = sizeof(m);
    m.header.msgh_remote_port = service;
    m.header.msgh_local_port = rp;
    m.body.msgh_descriptor_count = 1;
    m.memory.name = mem;
    m.memory.disposition = MACH_MSG_TYPE_COPY_SEND;
    m.memory.type = MACH_MSG_PORT_DESCRIPTOR;
    m.magic = SZ_SHARED_MAGIC;
    m.size = size;
    m.app_version = SZ_PROTOCOL_VERSION;

    kern_return_t kr = mach_msg(&m.header,
                                MACH_SEND_MSG | MACH_SEND_TIMEOUT,
                                sizeof(m),
                                0,
                                MACH_PORT_NULL,
                                2000,
                                MACH_PORT_NULL);
    if (kr == KERN_SUCCESS) {
        kr = mach_msg(&reply->msg.header,
                      MACH_RCV_MSG | MACH_RCV_TIMEOUT,
                      0,
                      sizeof(*reply),
                      rp,
                      timeout_ms,
                      MACH_PORT_NULL);
    }
    mach_port_mod_refs(mach_task_self(), rp, MACH_PORT_RIGHT_RECEIVE, -1);
    return kr;
}

static void *pulse_thread_fn(void *arg) {
    sz_ca_session_t *s = (sz_ca_session_t *)arg;
    mach_timebase_info_data_t tb = {0};
    mach_timebase_info(&tb);
    const double tps = tb.numer ? (1e9 * (double)tb.denom / (double)tb.numer) : 1e9;
    const uint64_t start_ticks = mach_absolute_time();
    const uint64_t pre_io_grace = (uint64_t)((double)SZ_ATTACH_GRACE_MS * 1e-3 * tps);
    uint64_t last_cb = 0;
    bool io_seen = false;
    while (atomic_load_explicit(&s->pulsing, memory_order_acquire)) {
        const uint64_t now = mach_absolute_time();
        const uint64_t cb = atomic_load_explicit(&s->callbacks, memory_order_acquire);
        if (cb > 0) {
            io_seen = true;
        }
        const bool within_pre_io = !io_seen && now >= start_ticks && (now - start_ticks) < pre_io_grace;
        if (within_pre_io || (io_seen && cb != last_cb)) {
            last_cb = cb;
            atomic_store_explicit((_Atomic uint64_t *)&s->block->app.app_pulse_ticks,
                                  now,
                                  memory_order_release);
        }
        usleep(150000);
    }
    return NULL;
}

int32_t sz_link_attach_block(sz_ca_session_t *s, uint32_t *out_owner_uid) {
    s->block_size = mach_vm_round_page(sizeof(sz_shared_block_t));
    mach_vm_address_t addr = 0;
    if (mach_vm_allocate(mach_task_self(), &addr, s->block_size, VM_FLAGS_ANYWHERE) != KERN_SUCCESS) {
        return -3;
    }
    s->block = (sz_shared_block_t *)addr;
    s->block->app.protect_clients = s->protect_clients;
    s->block->header.magic = SZ_SHARED_MAGIC;
    s->block->header.version = SZ_PROTOCOL_VERSION;
    s->block->header.ring_frames = SZ_RING_FRAMES;
    s->block->header.channels = SZ_CHANNELS;

    memory_object_size_t esz = s->block_size;
    if (mach_make_memory_entry_64(mach_task_self(),
                                  &esz,
                                  addr,
                                  VM_PROT_READ | VM_PROT_WRITE,
                                  &s->mem_entry,
                                  MACH_PORT_NULL) != KERN_SUCCESS) {
        return -3;
    }
    mach_port_t svc = MACH_PORT_NULL;
    if (bootstrap_look_up(bootstrap_port, SZ_SERVICE_NAME, &svc) != KERN_SUCCESS) {
        return -1;
    }
    atomic_store_explicit((_Atomic uint64_t *)&s->block->app.app_pulse_ticks,
                          mach_absolute_time(),
                          memory_order_release);
    sz_attach_reply_receive_t reply = {0};
    const kern_return_t kr = mach_exchange(svc, s->mem_entry, (uint32_t)s->block_size, &reply, 2500);
    mach_port_deallocate(mach_task_self(), svc);
    if (kr != KERN_SUCCESS || reply.msg.magic != SZ_SHARED_MAGIC) {
        return -2;
    }
    if (out_owner_uid) {
        *out_owner_uid = reply.msg.owner_uid;
    }
    if (reply.msg.status != SZ_ATTACH_OK) {
        return (int32_t)reply.msg.status;
    }
    s->attached = true;
    for (int i = 0; i < 200; ++i) {
        if (atomic_load_explicit((_Atomic uint32_t *)&s->block->driver.driver_attached,
                                 memory_order_acquire) != 0) {
            atomic_store_explicit(&s->pulsing, true, memory_order_release);
            if (pthread_create(&s->pulse_thread, NULL, pulse_thread_fn, s) != 0) {
                atomic_store_explicit(&s->pulsing, false, memory_order_release);
                return -3;
            }
            return 0;
        }
        usleep(10000);
    }
    return -2;
}

void sz_link_detach_block(sz_ca_session_t *s) {
    if (atomic_exchange(&s->pulsing, false)) {
        pthread_join(s->pulse_thread, NULL);
    }
    if (s->attached && s->block && s->mem_entry != MACH_PORT_NULL) {
        atomic_store_explicit((_Atomic uint32_t *)&s->block->app.clean_detach,
                              1u,
                              memory_order_release);
        mach_port_t svc = MACH_PORT_NULL;
        if (bootstrap_look_up(bootstrap_port, SZ_SERVICE_NAME, &svc) == KERN_SUCCESS) {
            sz_attach_reply_receive_t reply = {0};
            (void)mach_exchange(svc, MACH_PORT_NULL, 0, &reply, 500);
            mach_port_deallocate(mach_task_self(), svc);
        }
    }
    s->attached = false;
    if (s->mem_entry != MACH_PORT_NULL) {
        mach_port_deallocate(mach_task_self(), s->mem_entry);
        s->mem_entry = MACH_PORT_NULL;
    }
    if (s->block) {
        mach_vm_deallocate(mach_task_self(), (mach_vm_address_t)s->block, s->block_size);
        s->block = NULL;
    }
}

int32_t sz_ca_probe_attach(uint32_t *out_owner_uid) {
    sz_ca_session_t *s = (sz_ca_session_t *)calloc(1, sizeof(*s));
    if (!s) {
        return -3;
    }
    const int32_t st = sz_link_attach_block(s, out_owner_uid);
    sz_link_detach_block(s);
    free(s);
    return st;
}
