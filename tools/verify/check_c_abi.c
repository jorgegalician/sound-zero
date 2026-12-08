/*
 * Verifies C11 ABI headers (`sz_shared_layout.h` and `sound_zero_ffi.h`) compile cleanly
 * with strict warnings and pass all `_Static_assert` layout checks.
 */

#include "sz_shared_layout.h"
#include "sound_zero_ffi.h"

int main(void) {
    sz_shared_header_t hdr = {0};
    hdr.magic = SZ_SHARED_MAGIC;
    hdr.version = SZ_PROTOCOL_VERSION;
    hdr.ring_frames = SZ_RING_FRAMES;
    hdr.channels = SZ_CHANNELS;
    return (hdr.magic == SZ_SHARED_MAGIC && hdr.version == SZ_PROTOCOL_VERSION &&
            hdr.ring_frames == SZ_RING_FRAMES)
               ? 0
               : 1;
}
