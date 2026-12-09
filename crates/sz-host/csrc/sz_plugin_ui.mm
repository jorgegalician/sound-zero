/*
 * Sound Zero — Native macOS AppKit `NSWindow` hosting for AU (`CocoaUI` / `AUGenericView`)
 * and MIT VST3 (`IPlugView` + `IPlugFrame` live resizing).
 * Thread: Main thread only (AppKit requirement).
 */

#import <AppKit/AppKit.h>
#import <AudioToolbox/AudioToolbox.h>
#import <AudioUnit/AUCocoaUIView.h>
#import <CoreAudioKit/CoreAudioKit.h>

#include "pluginterfaces/gui/iplugview.h"
#include "sz_plugin_abi.h"

#include <atomic>

namespace Steinberg {
DEF_CLASS_IID(IPlugFrame)
}

using namespace Steinberg;

namespace {

class SzPlugFrame final : public IPlugFrame {
public:
    explicit SzPlugFrame(NSWindow *win) : window_(win) {}

    tresult PLUGIN_API queryInterface(const TUID iid, void **obj) override {
        if (FUnknownPrivate::iidEqual(iid, FUnknown::iid) ||
            FUnknownPrivate::iidEqual(iid, IPlugFrame::iid)) {
            *obj = static_cast<IPlugFrame *>(this);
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
    tresult PLUGIN_API resizeView(IPlugView *view, ViewRect *newSize) override {
        if (!view || !newSize || !window_) return kInvalidArgument;
        const CGFloat w = static_cast<CGFloat>(newSize->getWidth());
        const CGFloat h = static_cast<CGFloat>(newSize->getHeight());
        if (w <= 0 || h <= 0) return kInvalidArgument;
        __weak NSWindow *weakWin = window_;
        dispatch_async(dispatch_get_main_queue(), ^{
            NSWindow *win = weakWin;
            if (win) {
                [win setContentSize:NSMakeSize(w, h)];
            }
        });
        (void)view->onSize(newSize);
        return kResultOk;
    }

    void detachWindow() { window_ = nil; }

private:
    __weak NSWindow *window_;
    std::atomic<uint32> refs_{1};
};

}  // namespace

@interface SzPluginWindowController : NSObject <NSWindowDelegate>
@property(nonatomic, strong) NSWindow *window;
@property(nonatomic, assign) IPlugView *vst3View;
@property(nonatomic, assign) SzPlugFrame *vst3Frame;
- (void)closeAndCleanup;
@end

@implementation SzPluginWindowController

- (void)windowWillClose:(NSNotification *)notification {
    (void)notification;
    if (self.vst3View) {
        (void)self.vst3View->setFrame(nullptr);
        (void)self.vst3View->removed();
        self.vst3View->release();
        self.vst3View = nullptr;
    }
    if (self.vst3Frame) {
        self.vst3Frame->detachWindow();
        self.vst3Frame->release();
        self.vst3Frame = nullptr;
    }
    self.window.delegate = nil;
    self.window = nil;
}

- (void)closeAndCleanup {
    if (self.window) {
        [self.window close];
    }
}

@end

static NSView *createAuView(AudioUnit unit) {
    UInt32 dataSize = 0;
    Boolean writable = false;
    OSStatus st = AudioUnitGetPropertyInfo(
        unit, kAudioUnitProperty_CocoaUI, kAudioUnitScope_Global, 0, &dataSize, &writable);
    if (st == noErr && dataSize >= sizeof(AudioUnitCocoaViewInfo)) {
        auto *info = static_cast<AudioUnitCocoaViewInfo *>(std::malloc(dataSize));
        if (info) {
            if (AudioUnitGetProperty(
                    unit, kAudioUnitProperty_CocoaUI, kAudioUnitScope_Global, 0, info, &dataSize) ==
                noErr) {
                NSURL *bundleUrl = (__bridge_transfer NSURL *)info->mCocoaAUViewBundleLocation;
                NSString *className = (__bridge_transfer NSString *)info->mCocoaAUViewClass[0];
                NSBundle *bundle = [NSBundle bundleWithURL:bundleUrl];
                Class factoryClass = [bundle classNamed:className];
                if (factoryClass) {
                    id factory = [[factoryClass alloc] init];
                    if ([factory conformsToProtocol:@protocol(AUCocoaUIBase)]) {
                        NSView *v = [(id<AUCocoaUIBase>)factory uiViewForAudioUnit:unit
                                                                          withSize:NSMakeSize(800, 500)];
                        std::free(info);
                        if (v) return v;
                    }
                }
            }
            std::free(info);
        }
    }
    return [[AUGenericView alloc] initWithAudioUnit:unit];
}

extern "C" void *sz_ui_open_au_window(void *audio_unit, const char *title) {
    if (!audio_unit) return nullptr;
    AudioUnit unit = static_cast<AudioUnit>(audio_unit);
    NSView *view = createAuView(unit);
    if (!view) return nullptr;

    NSSize size = view.frame.size;
    if (size.width < 200 || size.height < 120) size = NSMakeSize(720, 480);

    NSWindow *win = [[NSWindow alloc]
        initWithContentRect:NSMakeRect(200, 200, size.width, size.height)
                  styleMask:(NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                             NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable)
                    backing:NSBackingStoreBuffered
                      defer:NO];
    [win setTitle:[NSString stringWithUTF8String:title ? title : "Audio Unit"]];
    [win setReleasedWhenClosed:NO];
    [win setContentView:view];
    [win center];
    [win makeKeyAndOrderFront:nil];

    SzPluginWindowController *ctrl = [[SzPluginWindowController alloc] init];
    ctrl.window = win;
    win.delegate = ctrl;
    return (__bridge_retained void *)ctrl;
}

extern "C" void *sz_ui_open_vst3_window(void *plug_view_ptr, const char *title) {
    if (!plug_view_ptr) return nullptr;
    auto *view = static_cast<IPlugView *>(plug_view_ptr);
    if (view->isPlatformTypeSupported(kPlatformTypeNSView) != kResultTrue) {
        return nullptr;
    }
    ViewRect rect{0, 0, 800, 500};
    (void)view->getSize(&rect);
    const CGFloat w = rect.getWidth() > 100 ? static_cast<CGFloat>(rect.getWidth()) : 800.0;
    const CGFloat h = rect.getHeight() > 100 ? static_cast<CGFloat>(rect.getHeight()) : 500.0;

    NSWindow *win = [[NSWindow alloc]
        initWithContentRect:NSMakeRect(200, 200, w, h)
                  styleMask:(NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                             NSWindowStyleMaskMiniaturizable |
                             (view->canResize() == kResultTrue ? NSWindowStyleMaskResizable : 0))
                    backing:NSBackingStoreBuffered
                      defer:NO];
    [win setTitle:[NSString stringWithUTF8String:title ? title : "VST3 Plug-in"]];
    [win setReleasedWhenClosed:NO];

    auto *frame = new SzPlugFrame(win);
    (void)view->setFrame(frame);
    if (view->attached((__bridge void *)win.contentView, kPlatformTypeNSView) != kResultOk) {
        (void)view->setFrame(nullptr);
        frame->detachWindow();
        frame->release();
        return nullptr;
    }

    [win center];
    [win makeKeyAndOrderFront:nil];

    SzPluginWindowController *ctrl = [[SzPluginWindowController alloc] init];
    ctrl.window = win;
    ctrl.vst3View = view;
    ctrl.vst3Frame = frame;
    win.delegate = ctrl;
    return (__bridge_retained void *)ctrl;
}

extern "C" void sz_ui_close_window(void *window_handle) {
    if (!window_handle) return;
    SzPluginWindowController *ctrl = (__bridge_transfer SzPluginWindowController *)window_handle;
    [ctrl closeAndCleanup];
}
