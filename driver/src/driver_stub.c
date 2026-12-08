/*
 * Sound Zero — Minimal C HAL Driver Skeleton (Stage 0 ABI placeholder).
 * Stage 1 will implement the full CoreAudio AudioServerPlugIn inside `coreaudiod`.
 */

#include "sz_shared_layout.h"

int sz_driver_abi_version(void) {
    return (int)SZ_PROTOCOL_VERSION;
}
