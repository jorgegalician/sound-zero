/*
 * Sound Zero — Narrow per-plug-in RT crash attribution (Invariant I7).
 *
 * The audio thread stores a pointer to the currently executing plug-in's immutable
 * ID string via a single wait-free atomic store (`sz_crash_guard_set_rt_plugin`) and
 * clears it immediately on return. Only if a fatal crash signal (`SIGSEGV`, `SIGBUS`,
 * `SIGILL`, `SIGFPE`, `SIGABRT`) fires while inside a plug-in's `process_rt` does the
 * async-signal-safe handler write that single plug-in ID to `loading_plugin.txt`.
 *
 * Ordinary unclean exits (`kill -9`, Force Quit, power loss, host panic outside a
 * plug-in) never write the sentinel and never blocklist healthy plug-ins.
 */

#include "sz_plugin_abi.h"

#include <fcntl.h>
#include <signal.h>
#include <pthread.h>
#include <stdatomic.h>
#include <string.h>
#include <unistd.h>

static char g_sentinel_path[1024];
static _Atomic(pthread_t) g_render_thread;
static _Atomic(const char *) g_rt_plugin_id = NULL;

static void sz_crash_signal_handler(int sig) {
    const char *id = atomic_load_explicit(&g_rt_plugin_id, memory_order_acquire);
    if (id != NULL && atomic_load(&g_render_thread) == pthread_self() && id[0] != '\0' && g_sentinel_path[0] != '\0') {
        size_t len = 0;
        while (len < 255 && id[len] != '\0') {
            ++len;
        }
        if (len > 0) {
            int fd = open(g_sentinel_path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
            if (fd >= 0) {
                ssize_t written = write(fd, id, len);
                (void)written;
                close(fd);
            }
        }
    }
    raise(sig);
}

void sz_crash_guard_init(const char *sentinel_path) {
    if (!sentinel_path || sentinel_path[0] == '\0') {
        g_sentinel_path[0] = '\0';
        return;
    }
    size_t len = strlen(sentinel_path);
    if (len >= sizeof(g_sentinel_path)) {
        g_sentinel_path[0] = '\0';
        return;
    }
    memcpy(g_sentinel_path, sentinel_path, len + 1);

    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = sz_crash_signal_handler;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = SA_RESETHAND | SA_NODEFER;

    const int sigs[] = {SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT};
    for (size_t i = 0; i < sizeof(sigs) / sizeof(sigs[0]); ++i) {
        (void)sigaction(sigs[i], &sa, NULL);
    }
}

void sz_crash_guard_set_rt_plugin(const char *plugin_id) {
    if (plugin_id) atomic_store_explicit(&g_render_thread, pthread_self(), memory_order_relaxed);
    atomic_store_explicit(&g_rt_plugin_id, plugin_id, memory_order_release);
}
