/*
 * Sound Zero — HAL Driver Mach IPC attach service, code-signature enforcement (Invariant I8),
 * and heartbeat watchdog (Invariant I1).
 * Thread: Dedicated attach & watch background threads inside `coreaudiod`.
 */

#include "driver_internal.h"

_Atomic(bool) g_safety_pending;

#include <CoreFoundation/CoreFoundation.h>
#include <Security/Security.h>
#include <errno.h>
#include <mach/mach_time.h>
#include <mach/mach_vm.h>
#include <servers/bootstrap.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static _Atomic(pid_t) g_owner_pid = 0;
static _Atomic(uid_t) g_owner_uid = 0;
static _Atomic(uint64_t) g_attach_tick = 0;
static SecRequirementRef g_requirement = NULL;

enum { SZ_REFUSAL_SLOTS = 32, SZ_REFUSAL_MEMORY_SECS = 5 };
typedef struct sz_refusal {
    pid_t pid;
    int pid_version;
    uint64_t tick;
} sz_refusal_t;

static sz_refusal_t g_refused[SZ_REFUSAL_SLOTS];
static int g_refused_next = 0;

void sz_load_app_requirement(void) {
    CFBundleRef bundle = CFBundleGetBundleWithIdentifier(CFSTR(SZ_DRIVER_BUNDLE_ID));
    CFURLRef url =
        bundle ? CFBundleCopyResourceURL(bundle, CFSTR("AppRequirement"), CFSTR("txt"), NULL)
               : NULL;
    char path[1024] = {0};
    const bool has_path =
        url && CFURLGetFileSystemRepresentation(url, true, (UInt8 *)path, sizeof(path));
    if (url) {
        CFRelease(url);
    }

    char text[1024] = {0};
    if (has_path) {
        FILE *f = fopen(path, "r");
        if (f) {
            const size_t n = fread(text, 1, sizeof(text) - 1, f);
            fclose(f);
            text[n] = '\0';
        }
    }
    if (text[0] != '\0') {
        CFStringRef raw = CFStringCreateWithCString(NULL, text, kCFStringEncodingUTF8);
        if (raw) {
            CFMutableStringRef trimmed = CFStringCreateMutableCopy(NULL, 0, raw);
            CFRelease(raw);
            CFStringTrimWhitespace(trimmed);
            SecRequirementRef req = NULL;
            if (CFStringGetLength(trimmed) > 0 &&
                SecRequirementCreateWithString(trimmed, kSecCSDefaultFlags, &req) == errSecSuccess) {
                g_requirement = req;
                CFRelease(trimmed);
                return;
            }
            CFRelease(trimmed);
        }
    }
    os_log_error(g_log, "Sound Zero: missing/invalid AppRequirement.txt; refusing all attaches");
}

static bool sender_meets_requirement(const audit_token_t *token) {
    if (!g_requirement) return false;
    CFDataRef token_data = CFDataCreate(NULL, (const UInt8 *)token, sizeof(*token));
    const void *keys[] = {kSecGuestAttributeAudit};
    const void *vals[] = {token_data};
    CFDictionaryRef attrs = CFDictionaryCreate(
        NULL, keys, vals, 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    SecCodeRef guest = NULL;
    OSStatus st = SecCodeCopyGuestWithAttributes(NULL, attrs, kSecCSDefaultFlags, &guest);
    bool ok = false;
    if (st == errSecSuccess && guest) {
        st = SecCodeCheckValidity(guest, kSecCSDefaultFlags, g_requirement);
        ok = (st == errSecSuccess);
        if (!ok) {
            os_log_error(g_log, "Sound Zero: attach refused (OSStatus %d)", (int)st);
        }
        CFRelease(guest);
    }
    CFRelease(attrs);
    CFRelease(token_data);
    return ok;
}

static bool recently_refused(const audit_token_t *t) {
    const uint64_t now = mach_absolute_time();
    const uint64_t ttl = (uint64_t)((double)SZ_REFUSAL_MEMORY_SECS * g_ticks_per_sec);
    const pid_t pid = (pid_t)t->val[5];
    const int ver = (int)t->val[7];
    for (int i = 0; i < SZ_REFUSAL_SLOTS; ++i) {
        if (g_refused[i].pid == pid && g_refused[i].pid_version == ver && g_refused[i].tick != 0 &&
            (now - g_refused[i].tick) < ttl) {
            return true;
        }
    }
    return false;
}

static void remember_refusal(const audit_token_t *t) {
    g_refused[g_refused_next] = (sz_refusal_t){
        .pid = (pid_t)t->val[5],
        .pid_version = (int)t->val[7],
        .tick = mach_absolute_time(),
    };
    g_refused_next = (g_refused_next + 1) % SZ_REFUSAL_SLOTS;
}

static bool send_reply(const mach_msg_header_t *in, sz_attach_status_t st, uint32_t owner_uid) {
    if (in->msgh_remote_port == MACH_PORT_NULL ||
        MACH_MSGH_BITS_REMOTE(in->msgh_bits) != MACH_MSG_TYPE_PORT_SEND_ONCE) {
        return false;
    }
    sz_attach_reply_t r = {0};
    r.header.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_PORT_SEND_ONCE, 0);
    r.header.msgh_size = sizeof(r);
    r.header.msgh_remote_port = in->msgh_remote_port;
    r.header.msgh_id = in->msgh_id + 100;
    r.magic = SZ_SHARED_MAGIC;
    r.status = (uint32_t)st;
    r.driver_version = SZ_PROTOCOL_VERSION;
    r.owner_uid = owner_uid;
    if (mach_msg(&r.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof(r), 0, MACH_PORT_NULL, 200,
                 MACH_PORT_NULL) != KERN_SUCCESS) {
        mach_msg_destroy(&r.header);
    }
    return true;
}

/* Attach & watch threads race here; the CAS lets only one announce a flip. */
static void set_visible(_Atomic(bool) *hidden, AudioObjectID dev, bool visible) {
    bool expect_hidden = visible;
    if (!atomic_compare_exchange_strong(hidden, &expect_hidden, !visible)) return;
    os_log(g_log, "Sound Zero device %u %{public}s", (unsigned)dev, visible ? "visible" : "hidden");
    if (g_host) {
        const AudioObjectPropertyAddress changed[2] = {
            {kAudioDevicePropertyIsHidden, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain},
            {kAudioDevicePropertyDeviceCanBeDefaultDevice, kAudioObjectPropertyScopeInput,
             kAudioObjectPropertyElementMain}};
        g_host->PropertiesChanged(g_host, dev, dev == SZ_OBJ_INPUT_DEVICE ? 2 : 1, changed);
    }
}

void sz_update_visibility(void) {
    static _Atomic(uint64_t) input_seen = 0;
    uint32_t slot = 0;
    const sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
    const uint64_t attach_t = atomic_load_explicit(&g_attach_tick, memory_order_acquire);
    const uint64_t now = mach_absolute_time();
    const bool alive = sz_app_is_alive(blk, now, attach_t, g_ticks_per_sec);
    if (alive && atomic_load((const _Atomic uint32_t *)&blk->app.input_active)) atomic_store(&input_seen, now);
    if (blk) sz_block_release(&g_blocks, slot);
    set_visible(&g_hidden, SZ_OBJ_DEVICE, alive);
    /* The app detaches for a moment to reopen its hardware; a recording app must not lose the
     * device over that. */
    const uint64_t seen = atomic_load(&input_seen);
    const double linger = (double)SZ_HEARTBEAT_TIMEOUT_MS * 1e-3 * g_ticks_per_sec;
    set_visible(&g_input_hidden, SZ_OBJ_INPUT_DEVICE, seen && (now <= seen || (double)(now - seen) < linger));
}

/* The rate of the input device: the app's choice while it is attached, and no change in between. */
double sz_wanted_input_rate(void) {
    uint32_t slot = 0;
    const sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
    const uint32_t hz = blk ? atomic_load((const _Atomic uint32_t *)&blk->app.input_sample_rate) : 0u;
    if (blk) sz_block_release(&g_blocks, slot);
    return hz >= SZ_MIN_SAMPLE_RATE_HZ && hz <= SZ_MAX_SAMPLE_RATE_HZ ? (double)hz : atomic_load(&g_input_rate);
}

/* Replies only on send-once rights, then destroys every remaining right/descriptor in the message. */
static void finish_msg(sz_attach_receive_t *m, sz_attach_status_t st, uint32_t owner_uid) {
    if (send_reply(&m->msg.header, st, owner_uid)) {
        m->msg.header.msgh_remote_port = MACH_PORT_NULL;
    }
    mach_msg_destroy(&m->msg.header);
}

void *sz_attach_thread(void *arg) {
    (void)arg;
    mach_port_t port = MACH_PORT_NULL;
    kern_return_t ckr = KERN_FAILURE;
    for (int tries = 0; tries < 120; ++tries) {
        ckr = bootstrap_check_in(bootstrap_port, SZ_SERVICE_NAME, &port);
        if (ckr == KERN_SUCCESS) break;
        if (tries == 0) {
            os_log(g_log, "Sound Zero: bootstrap_check_in busy (%d), waiting for old helper to exit",
                   (int)ckr);
        }
        usleep(250000);
    }
    if (ckr != KERN_SUCCESS) {
        os_log_error(g_log, "Sound Zero: bootstrap_check_in failed for %{public}s (%d)",
                     SZ_SERVICE_NAME, (int)ckr);
        return NULL;
    }

    mach_vm_size_t current_size = 0;
    for (;;) {
        sz_attach_receive_t m = {0};
        const kern_return_t kr = mach_msg(
            &m.msg.header,
            MACH_RCV_MSG | MACH_RCV_TRAILER_TYPE(MACH_MSG_TRAILER_FORMAT_0) |
                MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT),
            0,
            sizeof(m),
            port,
            MACH_MSG_TIMEOUT_NONE,
            MACH_PORT_NULL);
        if (kr != KERN_SUCCESS) continue;

        const bool shape_ok = (m.msg.header.msgh_bits & MACH_MSGH_BITS_COMPLEX) &&
                              m.msg.header.msgh_size == sizeof(m.msg) && m.msg.body.msgh_descriptor_count == 1 &&
                              m.msg.memory.type == MACH_MSG_PORT_DESCRIPTOR;
        const bool has_mem = shape_ok && m.msg.memory.name != MACH_PORT_NULL &&
                             m.msg.memory.disposition == MACH_MSG_TYPE_PORT_SEND;
        const bool trailer_ok = m.trailer.msgh_trailer_type == MACH_MSG_TRAILER_FORMAT_0 &&
                                m.trailer.msgh_trailer_size >= sizeof(mach_msg_audit_trailer_t);
        if (!shape_ok || !trailer_ok || m.msg.magic != SZ_SHARED_MAGIC) {
            finish_msg(&m, SZ_ATTACH_BAD_MESSAGE, 0);
            continue;
        }

        const audit_token_t token = m.trailer.msgh_audit;
        if (MACH_MSGH_BITS_REMOTE(m.msg.header.msgh_bits) != MACH_MSG_TYPE_PORT_SEND_ONCE ||
            recently_refused(&token)) {
            finish_msg(&m, SZ_ATTACH_REFUSED, 0);
            continue;
        }
        if (!sender_meets_requirement(&token)) {
            remember_refusal(&token);
            finish_msg(&m, SZ_ATTACH_REFUSED, 0);
            continue;
        }

        const pid_t sender_pid = (pid_t)token.val[5];
        const uid_t sender_uid = (uid_t)token.val[1];
        uint32_t cur_slot = 0;
        sz_shared_block_t *cur = sz_block_acquire(&g_blocks, &cur_slot);
        const pid_t owner = atomic_load_explicit(&g_owner_pid, memory_order_acquire);
        const bool owner_gone =
            !cur || owner == 0 || (kill(owner, 0) != 0 && errno == ESRCH) ||
            !sz_app_is_alive(cur, mach_absolute_time(),
                             atomic_load_explicit(&g_attach_tick, memory_order_acquire), g_ticks_per_sec);
        if (cur) sz_block_release(&g_blocks, cur_slot);
        if (cur && !owner_gone && owner != sender_pid) {
            finish_msg(&m, SZ_ATTACH_BUSY, atomic_load(&g_owner_uid));
            continue;
        }

        sz_shared_block_t *fresh = NULL;
        const bool is_detach = !has_mem && m.msg.size == 0;
        if (!is_detach) {
            const mach_vm_size_t expected_sz = mach_vm_round_page(sizeof(sz_shared_block_t));
            if (!has_mem || m.msg.app_version != SZ_PROTOCOL_VERSION || m.msg.size != expected_sz) {
                finish_msg(&m, m.msg.app_version != SZ_PROTOCOL_VERSION ? SZ_ATTACH_BAD_VERSION : SZ_ATTACH_BAD_MESSAGE, 0);
                continue;
            }
            mach_vm_address_t addr = 0;
            const kern_return_t mkr = mach_vm_map(
                mach_task_self(), &addr, m.msg.size, 0, VM_FLAGS_ANYWHERE, m.msg.memory.name, 0, FALSE,
                VM_PROT_READ | VM_PROT_WRITE, VM_PROT_READ | VM_PROT_WRITE, VM_INHERIT_NONE);
            if (mkr != KERN_SUCCESS) {
                finish_msg(&m, SZ_ATTACH_BAD_MESSAGE, 0);
                continue;
            }
            sz_shared_block_t *cand = (sz_shared_block_t *)addr;
            if (cand->header.magic == SZ_SHARED_MAGIC && cand->header.version == SZ_PROTOCOL_VERSION &&
                cand->header.ring_frames == SZ_RING_FRAMES && cand->header.channels == SZ_CHANNELS) {
                fresh = cand;
            } else {
                mach_vm_deallocate(mach_task_self(), addr, m.msg.size);
                finish_msg(&m, SZ_ATTACH_BAD_VERSION, 0);
                continue;
            }
        }
        if (fresh) {
            const double rate = atomic_load_explicit(&g_rate, memory_order_acquire);
            atomic_store_explicit((_Atomic uint64_t *)&fresh->driver.sample_rate_bits,
                                  sz_f64_to_u64(rate), memory_order_relaxed);
            atomic_store_explicit((_Atomic uint32_t *)&fresh->driver.applied_safety_frames,
                                  atomic_load(&g_safety), memory_order_relaxed);
            atomic_store_explicit((_Atomic uint64_t *)&fresh->driver.driver_pulse_ticks,
                                  mach_absolute_time(), memory_order_relaxed);
            atomic_store_explicit((_Atomic uint32_t *)&fresh->driver.driver_attached, 1u, memory_order_release);
            atomic_store(&g_owner_pid, sender_pid);
            atomic_store(&g_owner_uid, sender_uid);
            atomic_store_explicit(&g_attach_tick, mach_absolute_time(), memory_order_release);
            os_log(g_log, "Sound Zero attached: pid %d uid %u", (int)sender_pid, (unsigned)sender_uid);
        } else {
            atomic_store(&g_owner_pid, 0);
            atomic_store(&g_owner_uid, 0);
            atomic_store_explicit(&g_attach_tick, 0ull, memory_order_release);
            os_log(g_log, "Sound Zero detached by pid %d", (int)sender_pid);
        }

        atomic_store(&g_app_volume_seq, 0u); /* adopt the new session's volume/mute on first publish */
        atomic_store(&g_volume_settable, false);
        atomic_store(&g_app_mute_seq, 0u);
        atomic_store(&g_mute_settable, false);
        atomic_store(&g_mute_value, 0u);
        atomic_store(&g_latency, 0u);
        atomic_store(&g_safety_pending, false);
        uint32_t old_slot = 0;
        sz_shared_block_t *old = sz_block_swap_begin(&g_blocks, fresh, &old_slot);
        sz_clients_publish_all(fresh); /* clients connected before this app attached */
        const mach_vm_size_t old_size = current_size;
        current_size = fresh ? (mach_vm_size_t)m.msg.size : 0;

        sz_update_visibility();
        dispatch_semaphore_signal(g_watch_wake);
        finish_msg(&m, SZ_ATTACH_OK, 0);

        if (old) {
            while (!sz_block_slot_drained(&g_blocks, old_slot)) usleep(1000);
            mach_vm_deallocate(mach_task_self(), (mach_vm_address_t)old, old_size);
        }
    }
    return NULL;
}

void *sz_watch_thread(void *arg) {
    (void)arg;
    for (;;) {
        uint32_t slot = 0;
        sz_shared_block_t *peek = sz_block_acquire(&g_blocks, &slot);
        if (peek) sz_block_release(&g_blocks, slot);
        if (!peek && atomic_load(&g_input_hidden)) {
            dispatch_semaphore_wait(g_watch_wake, DISPATCH_TIME_FOREVER);
        } else {
            dispatch_semaphore_wait(
                g_watch_wake, dispatch_time(DISPATCH_TIME_NOW, 50 * NSEC_PER_MSEC));
        }

        sz_update_visibility();
        if (g_host && atomic_load(&g_input_rate) != sz_wanted_input_rate() &&
            !atomic_exchange(&g_input_rate_pending, true) &&
            g_host->RequestDeviceConfigurationChange(g_host, SZ_OBJ_INPUT_DEVICE, SZ_CHANGE_RATE, NULL) != noErr)
            atomic_store(&g_input_rate_pending, false);
        uint32_t req = 0, lat = 0;
        sz_shared_block_t *blk = sz_block_acquire(&g_blocks, &slot);
        const bool has_blk = (blk != NULL);
        if (blk) {
            if (!atomic_load_explicit(&g_hidden, memory_order_acquire)) {
                atomic_store_explicit((_Atomic uint64_t *)&blk->driver.driver_pulse_ticks,
                                      mach_absolute_time(), memory_order_release);
            }
            req = atomic_load_explicit(
                (const _Atomic uint32_t *)&blk->app.requested_safety_frames, memory_order_acquire);
            lat = atomic_load_explicit(
                (const _Atomic uint32_t *)&blk->app.reported_latency_frames, memory_order_acquire);
            if (lat > 65536u) lat = 65536u;
            sz_volume_poll_app(blk);
            sz_block_release(&g_blocks, slot);
        }
        if (has_blk && atomic_exchange(&g_latency, lat) != lat && g_host) {
            const AudioObjectPropertyAddress la = {
                kAudioDevicePropertyLatency, kAudioObjectPropertyScopeOutput,
                kAudioObjectPropertyElementMain};
            g_host->PropertiesChanged(g_host, SZ_OBJ_DEVICE, 1, &la);
        }
        if (has_blk && g_host && req >= SZ_MIN_SAFETY_OFFSET_FRAMES &&
            req <= SZ_MAX_SAFETY_OFFSET_FRAMES && req != atomic_load(&g_safety) &&
            !atomic_exchange(&g_safety_pending, true)) {
            if (g_host->RequestDeviceConfigurationChange(g_host, SZ_OBJ_DEVICE, SZ_CHANGE_SAFETY, NULL) != noErr)
                atomic_store(&g_safety_pending, false);
        }
    }
    return NULL;
}
