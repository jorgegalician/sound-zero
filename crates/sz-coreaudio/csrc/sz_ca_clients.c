/*
 * Sound Zero — per-app levels and gains over the driver's client table, and pid -> app identity.
 * Threads: UI (peaks), gain worker (gain writes). Reads driver-written slot fields atomically; writes only the
 * app-owned `gain_bits` / `gain_generation`.
 */

#include "sz_ca_bridge.h"

#include <CoreFoundation/CoreFoundation.h>
#include <CoreServices/CoreServices.h>
#include <limits.h>
#include <dlfcn.h>
#include <libproc.h>
#include <stdio.h>
#include <string.h>

static float take_peak(uint32_t *bits) {
    const uint32_t b = atomic_exchange_explicit((_Atomic uint32_t *)bits, 0u, memory_order_relaxed);
    float v = 0.0f;
    memcpy(&v, &b, sizeof(v));
    return (v >= 0.0f && v <= 64.0f) ? v : 0.0f;
}

uint32_t sz_ca_session_take_clients(sz_ca_session_t *s, sz_ca_client_t *out, uint32_t max, bool peaks) {
    if (!s || !s->block || !out) return 0;
    uint32_t n = 0;
    for (uint32_t i = 0; i < SZ_MAX_CLIENTS && n < max; ++i) {
        sz_client_slot_t *slot = &s->block->clients[i];
        const uint32_t id = atomic_load_explicit((_Atomic uint32_t *)&slot->client_id,
                                                 memory_order_acquire);
        if (id == 0) continue;
        out[n] = (sz_ca_client_t){
            .slot = i,
            .generation = atomic_load_explicit((_Atomic uint32_t *)&slot->generation,
                                               memory_order_relaxed),
            .pid = atomic_load_explicit((_Atomic int32_t *)&slot->pid, memory_order_relaxed),
            .peak_left = peaks ? take_peak(&slot->peak_left_bits) : 0,
            .peak_right = peaks ? take_peak(&slot->peak_right_bits) : 0,
            .gain_generation = atomic_load_explicit((_Atomic uint32_t *)&slot->gain_generation,
                                                    memory_order_relaxed),
        };
        const uint32_t g = atomic_load_explicit((_Atomic uint32_t *)&slot->gain_bits,
                                                memory_order_relaxed);
        memcpy(&out[n].gain, &g, sizeof(g));
        if (atomic_load((_Atomic uint32_t *)&slot->client_id) != id ||
            atomic_load((_Atomic uint32_t *)&slot->generation) != out[n].generation) continue;
        n += 1;
    }
    return n;
}

void sz_ca_session_set_client_gain(sz_ca_session_t *s, uint32_t slot, uint32_t generation,
                                   float gain) {
    if (!s || !s->block || slot >= SZ_MAX_CLIENTS) return;
    uint32_t bits = 0;
    memcpy(&bits, &gain, sizeof(bits));
    sz_client_slot_t *c = &s->block->clients[slot];
    atomic_store_explicit((_Atomic uint32_t *)&c->gain_bits, bits, memory_order_relaxed);
    atomic_store_explicit((_Atomic uint32_t *)&c->gain_generation, generation,
                          memory_order_release);
}

static void (*g_processes_changed)(void) = NULL;

static OSStatus ca_process_list_listener(AudioObjectID obj, UInt32 n_addrs,
                                         const AudioObjectPropertyAddress *addrs, void *ctx) {
    (void)obj; (void)n_addrs; (void)addrs; (void)ctx;
    g_processes_changed();
    return noErr;
}

static void install_process_list_listener(void) {
    const AudioObjectPropertyAddress a = {kAudioHardwarePropertyProcessObjectList,
                                          kAudioObjectPropertyScopeGlobal,
                                          kAudioObjectPropertyElementMain};
    (void)AudioObjectAddPropertyListener(kAudioObjectSystemObject, &a, ca_process_list_listener, NULL);
}

void sz_ca_watch_audio_processes(void (*changed)(void)) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    if (!g_processes_changed) g_processes_changed = changed;
    pthread_once(&once, install_process_list_listener);
}

static void copy_cf(CFStringRef str, char *dst, uint32_t cap) {
    if (!str || !CFStringGetCString(str, dst, cap, kCFStringEncodingUTF8)) dst[0] = 0;
}

static void fill_from_app_path(const char *path, sz_ca_app_identity_t *out);

/* The app a process plays for: its "responsible" process (Safari for its WebKit audio process,
 * Chrome for its helpers), then the outermost `.app` around that executable. Without an app
 * bundle, the executable name stands in for both id and name. */
bool sz_ca_app_identity(int32_t pid, sz_ca_app_identity_t *out) {
    if (!out || pid <= 0) return false;
    memset(out, 0, sizeof(*out));
    typedef pid_t (*responsible_fn)(pid_t);
    static responsible_fn responsible = NULL;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        responsible = (responsible_fn)dlsym(RTLD_DEFAULT, "responsibility_get_pid_responsible_for_pid");
    });
    const pid_t owner = responsible ? responsible(pid) : pid;
    char path[PROC_PIDPATHINFO_MAXSIZE] = {0};
    if (proc_pidpath(owner > 0 ? owner : pid, path, sizeof(path)) <= 0 &&
        proc_pidpath(pid, path, sizeof(path)) <= 0) {
        return false;
    }
    char *app = strstr(path, ".app/");
    if (!app) {
        const char *base = strrchr(path, '/');
        base = base ? base + 1 : path;
        snprintf(out->bundle_id, sizeof(out->bundle_id), "proc:%s", base);
        snprintf(out->name, sizeof(out->name), "%s", base);
        return true;
    }
    app[4] = 0;
    fill_from_app_path(path, out);
    return true;
}

/* Name, bundle id and path of the `.app` at `path` (falls back to its file name). */
static void fill_from_app_path(const char *path, sz_ca_app_identity_t *out) {
    snprintf(out->bundle_path, sizeof(out->bundle_path), "%s", path);
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;
    const size_t len = strlen(base);
    snprintf(out->name, sizeof(out->name), "%.*s", (int)(len > 4 ? len - 4 : len), base);
    CFURLRef url = CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)path,
                                                           (CFIndex)strlen(path), true);
    CFBundleRef bundle = url ? CFBundleCreate(NULL, url) : NULL;
    if (bundle) {
        copy_cf(CFBundleGetIdentifier(bundle), out->bundle_id, sizeof(out->bundle_id));
        CFTypeRef display = CFBundleGetValueForInfoDictionaryKey(bundle, CFSTR("CFBundleDisplayName"));
        if (!display) display = CFBundleGetValueForInfoDictionaryKey(bundle, kCFBundleNameKey);
        if (display && CFGetTypeID(display) == CFStringGetTypeID()) {
            copy_cf((CFStringRef)display, out->name, sizeof(out->name));
        }
        CFRelease(bundle);
    }
    if (url) CFRelease(url);
    if (!out->bundle_id[0]) snprintf(out->bundle_id, sizeof(out->bundle_id), "path:%s", path);
    if (!out->name[0]) snprintf(out->name, sizeof(out->name), "App");
}

bool sz_ca_app_identity_for_bundle_id(const char *bundle_id, sz_ca_app_identity_t *out) {
    if (!out || !bundle_id || !bundle_id[0]) return false;
    memset(out, 0, sizeof(*out));
    CFStringRef id = CFStringCreateWithCString(NULL, bundle_id, kCFStringEncodingUTF8);
    CFArrayRef urls = id ? LSCopyApplicationURLsForBundleIdentifier(id, NULL) : NULL;
    if (id) CFRelease(id);
    char path[PATH_MAX] = {0};
    const bool found = urls && CFArrayGetCount(urls) > 0 &&
                       CFURLGetFileSystemRepresentation(
                           (CFURLRef)CFArrayGetValueAtIndex(urls, 0), true, (UInt8 *)path,
                           sizeof(path));
    if (urls) CFRelease(urls);
    if (!found) return false;
    fill_from_app_path(path, out);
    snprintf(out->bundle_id, sizeof(out->bundle_id), "%s", bundle_id);
    return true;
}
