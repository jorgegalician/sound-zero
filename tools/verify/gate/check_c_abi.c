/*
 * Verifies C11 ABI headers (`sz_shared_layout.h` and `sound_zero_ffi.h`) compile cleanly
 * with strict warnings and pass all `_Static_assert` layout checks, then prints the C view of
 * every shared-memory field (`name offset size`) and ABI constant (`name value`).
 * `crates/sz-protocol/tests/c_abi_parity.rs` compiles & runs this file and compares each line
 * against Rust's `offset_of!`/`size_of` and constants, so a one-sided layout edit fails the gate.
 */

#include "sz_shared_layout.h"
#include "sound_zero_ffi.h"

#include <stdio.h>

#define FIELD(T, f) printf("%s.%s %zu %zu\n", #T, #f, offsetof(T, f), sizeof(((T *)0)->f))
#define CONST(name, v) printf("%s %llu\n", name, (unsigned long long)(v))

int main(void) {
    FIELD(sz_shared_header_t, magic);
    FIELD(sz_shared_header_t, version);
    FIELD(sz_shared_header_t, ring_frames);
    FIELD(sz_shared_header_t, channels);
    FIELD(sz_app_state_t, anchor_seq);
    FIELD(sz_app_state_t, epoch);
    FIELD(sz_app_state_t, anchor_sample_bits);
    FIELD(sz_app_state_t, anchor_host_ticks);
    FIELD(sz_app_state_t, ticks_per_frame_bits);
    FIELD(sz_app_state_t, clock_heartbeat_ticks);
    FIELD(sz_app_state_t, app_pulse_ticks);
    FIELD(sz_app_state_t, requested_safety_frames);
    FIELD(sz_app_state_t, clean_detach);
    FIELD(sz_app_state_t, volume_seq);
    FIELD(sz_app_state_t, volume_scalar_bits);
    FIELD(sz_app_state_t, protect_clients);
    FIELD(sz_app_state_t, mute_seq);
    FIELD(sz_app_state_t, mute_value);
    FIELD(sz_app_state_t, mute_settable);
    FIELD(sz_app_state_t, input_write_end);
    FIELD(sz_app_state_t, input_valid_start);
    FIELD(sz_app_state_t, input_active);
    FIELD(sz_app_state_t, input_sample_rate);
    FIELD(sz_app_state_t, volume_settable);
    FIELD(sz_app_state_t, reported_latency_frames);
    FIELD(sz_app_state_t, hardware_sample_rate_bits);
    FIELD(sz_driver_state_t, write_end);
    FIELD(sz_driver_state_t, sample_rate_bits);
    FIELD(sz_driver_state_t, cycles_written);
    FIELD(sz_driver_state_t, driver_pulse_ticks);
    FIELD(sz_driver_state_t, io_running);
    FIELD(sz_driver_state_t, driver_attached);
    FIELD(sz_driver_state_t, last_cycle_frames);
    FIELD(sz_driver_state_t, applied_safety_frames);
    FIELD(sz_driver_state_t, volume_seq);
    FIELD(sz_driver_state_t, volume_scalar_bits);
    FIELD(sz_driver_state_t, valid_start);
    FIELD(sz_driver_state_t, ring_epoch);
    FIELD(sz_driver_state_t, clock_retries);
    FIELD(sz_driver_state_t, clock_resets);
    FIELD(sz_driver_state_t, mute_seq);
    FIELD(sz_driver_state_t, mute_value);
    FIELD(sz_shared_block_t, header);
    FIELD(sz_shared_block_t, app);
    FIELD(sz_shared_block_t, driver);
    CONST("ring_offset", offsetof(sz_shared_block_t, ring));
    CONST("clients_offset", offsetof(sz_shared_block_t, clients));
    CONST("MAX_CLIENTS", SZ_MAX_CLIENTS);
    CONST("client_slot_size", sizeof(sz_client_slot_t));
    CONST("input_ring_offset", offsetof(sz_shared_block_t, input_ring));
    CONST("INPUT_CHANNELS", SZ_INPUT_CHANNELS);
    CONST("INPUT_RING_FRAMES", SZ_INPUT_RING_FRAMES);
    CONST("SHARED_MAGIC", SZ_SHARED_MAGIC);
    CONST("PROTOCOL_VERSION", SZ_PROTOCOL_VERSION);
    CONST("RING_FRAMES", SZ_RING_FRAMES);
    CONST("RING_CHANNELS", SZ_CHANNELS);
    CONST("MIN_SAMPLE_RATE_HZ", SZ_MIN_SAMPLE_RATE_HZ);
    CONST("MAX_SAMPLE_RATE_HZ", SZ_MAX_SAMPLE_RATE_HZ);
    CONST("MIN_BUFFER_FRAMES", SZ_MIN_BUFFER_FRAMES);
    CONST("MAX_BUFFER_FRAMES", SZ_MAX_BUFFER_FRAMES);
    CONST("MAX_SAFETY_OFFSET_FRAMES", SZ_MAX_SAFETY_OFFSET_FRAMES);
    CONST("DEFAULT_SAFETY_OFFSET_FRAMES", SZ_DEFAULT_SAFETY_OFFSET_FRAMES);
    CONST("HEARTBEAT_TIMEOUT_MS", SZ_HEARTBEAT_TIMEOUT_MS);
    CONST("MAX_SILENCE_RECOVERY_MS", SZ_MAX_SILENCE_RECOVERY_MS);
    return 0;
}
