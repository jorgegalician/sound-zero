/*
 * Sound Zero — Spec-compliant MIT VST3 host support interfaces:
 *   - IAttributeList & IMessage (via IHostApplication::createInstance)
 *   - IBStream (in-memory state serialization)
 *   - Lock-free SPSC parameter-edit ring (Main/UI -> Audio thread, zero RT allocs)
 *   - Pre-allocated IParameterChanges / IParamValueQueue (ProcessData::inputParameterChanges)
 *   - IComponentHandler (connects IEditController UI edits to IAudioProcessor)
 */

#ifndef SOUND_ZERO_VST3_SUPPORT_HPP
#define SOUND_ZERO_VST3_SUPPORT_HPP

#include <atomic>
#include <cstring>
#include <map>
#include <string>
#include <vector>

#include "pluginterfaces/base/ibstream.h"
#include "pluginterfaces/base/ustring.h"
#include "pluginterfaces/vst/ivstattributes.h"
#include "pluginterfaces/vst/ivsteditcontroller.h"
#include "pluginterfaces/vst/ivsthostapplication.h"
#include "pluginterfaces/vst/ivstmessage.h"
#include "pluginterfaces/vst/ivstparameterchanges.h"

namespace sz_vst3 {

using namespace Steinberg;
using namespace Steinberg::Vst;

class SzAttributeList final : public IAttributeList {
public:
    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IAttributeList::iid)) {
            *obj = static_cast<IAttributeList *>(this); addRef(); return kResultOk;
        }
        *obj = nullptr; return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return ++refs_; }
    uint32 PLUGIN_API release() override {
        const uint32 r = --refs_; if (r == 0) delete this; return r;
    }

    tresult PLUGIN_API setInt(AttrID id, int64 value) override {
        if (!id) return kInvalidArgument;
        ints_[id] = value; return kResultOk;
    }
    tresult PLUGIN_API getInt(AttrID id, int64 &value) override {
        if (!id) return kInvalidArgument;
        auto it = ints_.find(id);
        if (it == ints_.end()) return kResultFalse;
        value = it->second; return kResultOk;
    }
    tresult PLUGIN_API setFloat(AttrID id, double value) override {
        if (!id) return kInvalidArgument;
        floats_[id] = value; return kResultOk;
    }
    tresult PLUGIN_API getFloat(AttrID id, double &value) override {
        if (!id) return kInvalidArgument;
        auto it = floats_.find(id);
        if (it == floats_.end()) return kResultFalse;
        value = it->second; return kResultOk;
    }
    tresult PLUGIN_API setString(AttrID id, const TChar *string) override {
        if (!id || !string) return kInvalidArgument;
        size_t len = 0;
        while (string[len] != 0) ++len;
        strings_[id].assign(string, string + len + 1);
        return kResultOk;
    }
    tresult PLUGIN_API getString(AttrID id, TChar *string, uint32 size_bytes) override {
        if (!id || !string || size_bytes < sizeof(TChar)) return kInvalidArgument;
        auto it = strings_.find(id);
        if (it == strings_.end()) return kResultFalse;
        const size_t max_chars = size_bytes / sizeof(TChar);
        const size_t n = it->second.size() < max_chars ? it->second.size() : max_chars - 1;
        std::memcpy(string, it->second.data(), n * sizeof(TChar));
        string[n] = 0;
        return kResultOk;
    }
    tresult PLUGIN_API setBinary(AttrID id, const void *data, uint32 size_bytes) override {
        if (!id || (!data && size_bytes > 0)) return kInvalidArgument;
        auto &v = bins_[id];
        v.resize(size_bytes);
        if (size_bytes > 0) std::memcpy(v.data(), data, size_bytes);
        return kResultOk;
    }
    tresult PLUGIN_API getBinary(AttrID id, const void *&data, uint32 &size_bytes) override {
        if (!id) return kInvalidArgument;
        auto it = bins_.find(id);
        if (it == bins_.end()) return kResultFalse;
        data = it->second.data();
        size_bytes = static_cast<uint32>(it->second.size());
        return kResultOk;
    }

private:
    std::atomic<uint32> refs_{1};
    std::map<std::string, int64> ints_;
    std::map<std::string, double> floats_;
    std::map<std::string, std::vector<TChar>> strings_;
    std::map<std::string, std::vector<uint8_t>> bins_;
};

class SzMessage final : public IMessage {
public:
    SzMessage() : attrs_(new SzAttributeList()) {}
    ~SzMessage() {
        if (attrs_) attrs_->release();
    }

    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IMessage::iid)) {
            *obj = static_cast<IMessage *>(this);
            addRef();
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return ++refs_; }
    uint32 PLUGIN_API release() override {
        const uint32 r = --refs_;
        if (r == 0) delete this;
        return r;
    }

    FIDString PLUGIN_API getMessageID() override { return id_.c_str(); }
    void PLUGIN_API setMessageID(FIDString id) override { id_ = id ? id : ""; }
    IAttributeList *PLUGIN_API getAttributes() override { return attrs_; }

private:
    std::atomic<uint32> refs_{1};
    std::string id_;
    SzAttributeList *attrs_;
};

class SzHostApplication final : public IHostApplication {
public:
    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IHostApplication::iid)) {
            *obj = static_cast<IHostApplication *>(this);
            addRef();
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return 1; }
    uint32 PLUGIN_API release() override { return 1; }

    tresult PLUGIN_API getName(String128 name) override {
        UString128("Sound Zero").copyTo(name, 128);
        return kResultOk;
    }
    tresult PLUGIN_API createInstance(TUID cid, TUID iid, void **obj) override {
        if (!obj) return kInvalidArgument;
        *obj = nullptr;
        if (FUnknownPrivate::iidEqual(cid, IMessage::iid) &&
            (FUnknownPrivate::iidEqual(iid, IMessage::iid) ||
             FUnknownPrivate::iidEqual(iid, FUnknown::iid))) {
            *obj = new SzMessage();
            return kResultOk;
        }
        if (FUnknownPrivate::iidEqual(cid, IAttributeList::iid) &&
            (FUnknownPrivate::iidEqual(iid, IAttributeList::iid) ||
             FUnknownPrivate::iidEqual(iid, FUnknown::iid))) {
            *obj = new SzAttributeList();
            return kResultOk;
        }
        return kNotImplemented;
    }
};

class SzMemoryStream final : public IBStream {
public:
    std::vector<uint8_t> bytes;
    int64 pos = 0;

    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IBStream::iid)) {
            *obj = static_cast<IBStream *>(this);
            addRef();
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return ++refs_; }
    uint32 PLUGIN_API release() override {
        const uint32 r = --refs_;
        if (r == 0) delete this;
        return r;
    }
    tresult PLUGIN_API read(void *buffer, int32 num_bytes, int32 *num_read) override {
        if (!buffer || num_bytes < 0) return kInvalidArgument;
        const int64 avail = static_cast<int64>(bytes.size()) - pos;
        const int32 n = avail > 0 ? static_cast<int32>(avail < num_bytes ? avail : num_bytes) : 0;
        if (n > 0) {
            std::memcpy(buffer, bytes.data() + pos, static_cast<size_t>(n));
            pos += n;
        }
        if (num_read) *num_read = n;
        return kResultOk;
    }
    tresult PLUGIN_API write(void *buffer, int32 num_bytes, int32 *num_written) override {
        static constexpr size_t kMaxBytes = 64u * 1024u * 1024u;
        if (!buffer || num_bytes < 0 || pos < 0) return kInvalidArgument;
        const size_t cur = static_cast<size_t>(pos), n = static_cast<size_t>(num_bytes);
        if (cur > kMaxBytes || n > kMaxBytes - cur) return kOutOfMemory;
        const size_t end = cur + n;
        if (end > bytes.size()) {
            try { bytes.resize(end); } catch (...) { return kOutOfMemory; }
        }
        if (n > 0) { std::memcpy(bytes.data() + cur, buffer, n); pos += num_bytes; }
        if (num_written) *num_written = num_bytes;
        return kResultOk;
    }
    tresult PLUGIN_API seek(int64 offset, int32 mode, int64 *result) override {
        static constexpr int64 kMaxPos = 64LL * 1024LL * 1024LL;
        int64 base = 0;
        if (mode == kIBSeekSet) base = 0;
        else if (mode == kIBSeekCur) base = pos;
        else if (mode == kIBSeekEnd) base = static_cast<int64>(bytes.size());
        else return kInvalidArgument;
        int64 next = 0;
        if (__builtin_add_overflow(base, offset, &next)) next = (offset < 0) ? 0 : kMaxPos;
        pos = (next < 0) ? 0 : (next > kMaxPos ? kMaxPos : next);
        if (result) *result = pos;
        return kResultOk;
    }
    tresult PLUGIN_API tell(int64 *result) override {
        if (result) *result = pos;
        return kResultOk;
    }

private:
    std::atomic<uint32> refs_{1};
};

// Lock-free SPSC ring: Main/UI thread pushes (ParamID, ParamValue); Audio thread pops.
struct SzParamEvent {
    ParamID id;
    ParamValue value;
};

class SzParamRing {
public:
    static constexpr uint32_t kCap = 512;
    bool push(ParamID id, ParamValue value) {
        const uint32_t w = write_.load(std::memory_order_relaxed);
        const uint32_t next = (w + 1u) & (kCap - 1u);
        if (next == read_.load(std::memory_order_acquire)) return false;
        buf_[w] = SzParamEvent{id, value};
        write_.store(next, std::memory_order_release);
        return true;
    }
    bool pop(SzParamEvent &out) {
        const uint32_t r = read_.load(std::memory_order_relaxed);
        if (r == write_.load(std::memory_order_acquire)) return false;
        out = buf_[r];
        read_.store((r + 1u) & (kCap - 1u), std::memory_order_release);
        return true;
    }

private:
    SzParamEvent buf_[kCap]{};
    std::atomic<uint32_t> write_{0};
    std::atomic<uint32_t> read_{0};
};

// Pre-allocated, zero-allocation IParamValueQueue & IParameterChanges for Audio thread.
class SzParamValueQueue final : public IParamValueQueue {
public:
    static constexpr int32 kMaxPoints = 16;

    void reset(ParamID id) {
        id_ = id;
        count_ = 0;
    }
    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IParamValueQueue::iid)) {
            *obj = static_cast<IParamValueQueue *>(this);
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return 1; }
    uint32 PLUGIN_API release() override { return 1; }

    ParamID PLUGIN_API getParameterId() override { return id_; }
    int32 PLUGIN_API getPointCount() override { return count_; }
    tresult PLUGIN_API getPoint(int32 index, int32 &sampleOffset, ParamValue &value) override {
        if (index < 0 || index >= count_) return kInvalidArgument;
        sampleOffset = offsets_[index];
        value = values_[index];
        return kResultOk;
    }
    tresult PLUGIN_API addPoint(int32 sampleOffset, ParamValue value, int32 &index) override {
        if (count_ >= kMaxPoints) {
            offsets_[kMaxPoints - 1] = sampleOffset;
            values_[kMaxPoints - 1] = value;
            index = kMaxPoints - 1;
            return kResultOk;
        }
        offsets_[count_] = sampleOffset;
        values_[count_] = value;
        index = count_++;
        return kResultOk;
    }

private:
    ParamID id_ = 0;
    int32 count_ = 0;
    int32 offsets_[kMaxPoints]{};
    ParamValue values_[kMaxPoints]{};
};

class SzParamChanges final : public IParameterChanges {
public:
    static constexpr int32 kMaxQueues = 64;

    void clear() { count_ = 0; }
    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IParameterChanges::iid)) {
            *obj = static_cast<IParameterChanges *>(this);
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return 1; }
    uint32 PLUGIN_API release() override { return 1; }

    int32 PLUGIN_API getParameterCount() override { return count_; }
    IParamValueQueue *PLUGIN_API getParameterData(int32 index) override {
        if (index < 0 || index >= count_) return nullptr;
        return &queues_[index];
    }
    IParamValueQueue *PLUGIN_API addParameterData(const ParamID &id, int32 &index) override {
        for (int32 i = 0; i < count_; ++i) {
            if (queues_[i].getParameterId() == id) {
                index = i;
                return &queues_[i];
            }
        }
        if (count_ >= kMaxQueues) return nullptr;
        queues_[count_].reset(id);
        index = count_++;
        return &queues_[index];
    }

private:
    int32 count_ = 0;
    SzParamValueQueue queues_[kMaxQueues]{};
};

class SzComponentHandler final : public IComponentHandler {
public:
    explicit SzComponentHandler(SzParamRing *ring) : ring_(ring) {}
    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IComponentHandler::iid)) {
            *obj = static_cast<IComponentHandler *>(this); addRef(); return kResultOk;
        }
        *obj = nullptr; return kNoInterface;
    }
    uint32 PLUGIN_API addRef() override { return ++refs_; }
    uint32 PLUGIN_API release() override {
        const uint32 r = --refs_; if (r == 0) delete this; return r;
    }

    tresult PLUGIN_API beginEdit(ParamID) override { return kResultOk; }
    tresult PLUGIN_API performEdit(ParamID id, ParamValue valueNormalized) override {
        if (SzParamRing *r = ring_.load(std::memory_order_acquire)) (void)r->push(id, valueNormalized);
        return kResultOk;
    }
    tresult PLUGIN_API endEdit(ParamID) override { return kResultOk; }
    tresult PLUGIN_API restartComponent(int32 flags) override {
        if (flags & kLatencyChanged) latency_dirty.store(true);
        return (flags & ~kLatencyChanged) ? kNotImplemented : kResultOk;
    }
    std::atomic<bool> latency_dirty{true};
    void detach() { ring_.store(nullptr, std::memory_order_release); }
private:
    std::atomic<SzParamRing *> ring_;
    std::atomic<uint32> refs_{1};
};

}  // namespace sz_vst3

#endif /* SOUND_ZERO_VST3_SUPPORT_HPP */
