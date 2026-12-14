/* Included by the hardware IOProc and continuity harness. Never wait for the UI.
 * Only the producer writes free slots. Only the control thread releases them. */
#include <mach/mach_time.h>

static void record_incident(sz_ca_session_t *s, sz_ca_incident_t event, uint64_t entry) {
    event.host_ticks = entry;
    if (s->previous_entry && entry >= s->previous_entry && s->ticks_per_sec > 0)
        event.entry_interval_us = (uint64_t)((double)(entry - s->previous_entry) * 1e6 / s->ticks_per_sec);
    s->previous_entry = entry;
    event.hardware_overloads = atomic_load_explicit(&s->overloads, memory_order_relaxed);
    event.virtual_overloads = atomic_load_explicit(&s->virtual_overloads, memory_order_relaxed);
    if (s->block)
        event.clock_resets = atomic_load((_Atomic uint64_t *)&s->block->driver.clock_resets);
    const sz_ca_incident_t *prev = &s->last_status;
    event.clock_restarted = event.clock_resets != prev->clock_resets;
    const bool change = event.running != prev->running || event.ring_epoch != prev->ring_epoch ||
        event.applied_safety != prev->applied_safety || event.requested_safety != prev->requested_safety ||
        event.hardware_overloads != prev->hardware_overloads ||
        event.virtual_overloads != prev->virtual_overloads || event.clock_restarted;
    const bool fault = event.missing_frames || event.output_gap_frames || event.invalid_output ||
        event.render_overrun || event.deadline_miss;
    bool consecutive = s->previous_fault;
    s->previous_fault = fault;
    if (!change && !fault) return;
    /* Keep the onset of a sustained fault. Limit repeats so a stuck writer
     * doesn't wipe the whole pre-fault history in a fraction of a second. */
    if (!change && consecutive &&
        !!event.missing_frames == !!prev->missing_frames &&
        !!event.preroll_frames == !!prev->preroll_frames && event.invalidated == prev->invalidated &&
        (event.margin_frames < 0) == (prev->margin_frames < 0) &&
        !!event.output_gap_frames == !!prev->output_gap_frames &&
        event.deadline_miss == prev->deadline_miss && event.render_overrun == prev->render_overrun &&
        event.invalid_output == prev->invalid_output && event.settling == prev->settling &&
        (double)(entry - prev->host_ticks) < 0.25 * s->ticks_per_sec) {
        return;
    }
    s->last_status = event;
    uint64_t w = atomic_load_explicit(&s->incident_write, memory_order_relaxed);
    uint64_t r = atomic_load_explicit(&s->incident_read, memory_order_acquire);
    if (w - r >= SZ_INCIDENT_CAPACITY) {
        atomic_fetch_add_explicit(&s->incident_drops, 1, memory_order_relaxed);
        return;
    }
    s->incidents[w % SZ_INCIDENT_CAPACITY] = event;
    atomic_store_explicit(&s->incident_write, w + 1, memory_order_release);
}

static void invalid_output(sz_ca_session_t *s, uint64_t entry) {
    atomic_fetch_add(&s->invalid_blocks, 1);
    sz_ca_incident_t event = {.invalid_output = 1, .callback = atomic_load(&s->callbacks) + 1};
    record_incident(s, event, entry);
}

/* Control thread. Convert absolute ticks to age at snapshot, including on a
 * non-consuming export between UI ticks. No clock or file calls on the writer. */
uint32_t sz_ca_session_incidents(sz_ca_session_t *s, sz_ca_incident_t *out, uint32_t capacity,
                                 bool consume, uint64_t *drops) {
    uint64_t r = atomic_load_explicit(&s->incident_read, memory_order_relaxed);
    uint64_t w = atomic_load_explicit(&s->incident_write, memory_order_acquire);
    *drops = atomic_load_explicit(&s->incident_drops, memory_order_relaxed);
    if (w == r) return 0;
    uint64_t now = mach_absolute_time();
    uint32_t count = w - r > capacity ? capacity : (uint32_t)(w - r);
    for (uint32_t i = 0; i < count; ++i) {
        out[i] = s->incidents[(r+i) % SZ_INCIDENT_CAPACITY];
        uint64_t ticks = out[i].host_ticks;
        out[i].host_ticks = now > ticks ? (uint64_t)((double)(now - ticks) * 1e6 / s->ticks_per_sec) : 0;
    }
    if (consume) atomic_store_explicit(&s->incident_read, r + count, memory_order_release);
    return count;
}
