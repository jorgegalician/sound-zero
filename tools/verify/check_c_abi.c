/*
 * Verifies C11 ABI headers (`sz_shared_layout.h` and `sound_zero_ffi.h`) compile cleanly
 * with strict warnings and pass all `_Static_assert` layout checks.
 */

#include "sz_shared_layout.h"
#include "sound_zero_ffi.h"

int main(void) {
    sz_shared_control_t ctrl = {0};
    ctrl.magic = SZ_SHARED_MAGIC;
    ctrl.version = SZ_PROTOCOL_VERSION;
    return (ctrl.magic == SZ_SHARED_MAGIC && ctrl.version == SZ_PROTOCOL_VERSION) ? 0 : 1;
}
