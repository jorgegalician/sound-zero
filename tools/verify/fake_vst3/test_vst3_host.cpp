// The production VST3 host against a fake plug-in (D36): saved state is complete, and every plug-in
// gets the buses it asked for. Usage: test_vst3_host <Fake.vst3>
#include "sz_vst3_internal.hpp"
#include "sz_vst3_state.hpp"

#include <cassert>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <string>

// The editor window lives in `sz_plugin_ui.mm`; this test opens none.
extern "C" void *sz_ui_open_vst3_window(void *, const char *) { return nullptr; }
extern "C" void sz_ui_close_window(void *) {}

static const std::string kSidechain = "01" + std::string(30, '0');
static const std::string kMono = "02" + std::string(30, '0');
using Bytes = std::vector<uint8_t>;

static sz_vst3_instance_t *open(const char *bundle, const std::string &id) {
    sz_vst3_instance_t *inst = nullptr;
    const int32_t rc = sz_vst3_open(bundle, id.c_str(), 48000.0, 64, &inst);
    assert(rc == 0 && inst);
    return inst;
}

static void expect(sz_vst3_instance_t *inst, float want_l, float want_r) {
    float l[64], r[64];
    std::fill(l, l + 64, 0.5f);
    std::fill(r, r + 64, 0.25f);
    assert(sz_vst3_process_rt(inst, l, r, 64));
    for (int i = 0; i < 64; ++i)
        if (std::fabs(l[i] - want_l) > 1e-6f || std::fabs(r[i] - want_r) > 1e-6f) {
            std::printf("sample %d: got %g %g, want %g %g\n", i, l[i], r[i], want_l, want_r);
            std::exit(1);
        }
}

static Bytes save(sz_vst3_instance_t *inst) {
    uint8_t *data = nullptr;
    size_t len = 0;
    assert(sz_vst3_get_state(inst, &data, &len));
    Bytes out(data, data + len);
    sz_vst3_free_bytes(data);
    return out;
}

int main(int argc, char **argv) {
    assert(argc == 2);
    const char *bundle = argv[1];

    // Layouts: a sidechain must be passed but stay silent; a mono plug-in gets the mono sum.
    sz_vst3_instance_t *a = open(bundle, kSidechain);
    expect(a, 0.5f, 0.25f);
    sz_vst3_instance_t *mono = open(bundle, kMono);
    expect(mono, 0.375f, 0.375f);
    assert(sz_vst3_perform_edit(mono, 0, 0.5));
    expect(mono, 0.1875f, 0.1875f);
    sz_vst3_close(mono);

    // State: a delivered edit, an editor-only value, and an edit made while bypassed (no block
    // runs after it) must all survive a reload, more than once.
    assert(sz_vst3_perform_edit(a, 0, 0.75));
    assert(sz_vst3_perform_edit(a, 1, 0.625));
    expect(a, 0.375f, 0.1875f);  // delivers both, so only the controller state still has "Page"
    assert(a->param_edits->pending().empty());
    assert(sz_vst3_perform_edit(a, 0, 0.5));
    Bytes saved = save(a);
    sz_vst3_close(a);
    for (int reload = 0; reload < 2; ++reload) {
        sz_vst3_instance_t *b = open(bundle, kSidechain);
        assert(sz_vst3_set_state(b, saved.data(), saved.size()));
        assert(b->controller->getParamNormalized(0) == 0.5);
        assert(b->controller->getParamNormalized(1) == 0.625);
        assert(save(b) == saved);
        if (reload == 1) expect(b, 0.25f, 0.125f);
        sz_vst3_close(b);
    }

    sz_vst3_instance_t *c = open(bundle, kSidechain);
    // Settings saved before D36 are the component's bytes alone. Loading replaces waiting edits.
    const double old_gain = 0.25;
    assert(sz_vst3_perform_edit(c, 0, 1.0));
    assert(sz_vst3_set_state(c, reinterpret_cast<const uint8_t *>(&old_gain), sizeof(old_gain)));
    expect(c, 0.125f, 0.0625f);
    // Damaged bytes are refused at every length and leave the plug-in as it was.
    for (size_t len = 8; len < saved.size(); ++len) assert(!sz_vst3_set_state(c, saved.data(), len));
    Bytes huge = saved;
    std::fill(huge.begin() + 8, huge.begin() + 20, 0xff);
    assert(!sz_vst3_set_state(c, huge.data(), huge.size()));
    expect(c, 0.125f, 0.0625f);
    sz_vst3_close(c);

    // Without controller state or waiting edits, the format stays the plain component bytes.
    sz_vst3::SzSavedState plain;
    plain.component = {1, 2, 3};
    assert(plain.encode() == plain.component);
    std::puts("VST3 host: state is complete and every plug-in gets its own bus layout");
    return 0;
}
