/* Sound Zero FFI — narrow C ABI for native macOS SwiftUI host */
#ifndef SOUND_ZERO_FFI_H
#define SOUND_ZERO_FFI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct SzApp SzApp;

SzApp *sz_app_new(void);
void sz_app_free(SzApp *app);
char *sz_app_tick_json(SzApp *app);
int32_t sz_app_dispatch_json(SzApp *app, const char *cmd_json);
char *sz_app_list_plugins_json(const char *filter);
char *sz_app_diagnostics_json(SzApp *app);
int32_t sz_app_run_vst3_scan_child(const char *bundle_path);
void sz_string_free(char *ptr);

#ifdef __cplusplus
}
#endif

#endif /* SOUND_ZERO_FFI_H */
