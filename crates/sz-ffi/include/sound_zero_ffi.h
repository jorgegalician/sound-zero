/* Sound Zero FFI — narrow C ABI for SwiftUI host */
#ifndef SOUND_ZERO_FFI_H
#define SOUND_ZERO_FFI_H

#include <stdint.h>

typedef struct SzHandle SzHandle;

SzHandle *sz_handle_new(void);
void sz_handle_free(SzHandle *handle);
char *sz_state_snapshot_json(const SzHandle *handle);
int32_t sz_dispatch_event_json(SzHandle *handle, const char *event_json);
void sz_string_free(char *ptr);

#endif /* SOUND_ZERO_FFI_H */
