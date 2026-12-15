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
@property(nonatomic, assign) BOOL pinned;
@property(nonatomic, strong) NSButton *pinButton;
@property(nonatomic, strong) id globalMonitor;
@property(nonatomic, strong) id localMonitor;
- (void)installTitlebarPinButton;
- (void)scheduleMonitors;
- (void)closeAndCleanup;
@end

static NSImage *createPinGlyphImage(void) {
    NSImage *img = [NSImage imageWithSize:NSMakeSize(14, 14)
                                  flipped:YES
                           drawingHandler:^BOOL(NSRect dstRect) {
                               const CGFloat s = dstRect.size.width / 24.0;
                               NSBezierPath *path = [NSBezierPath bezierPath];
                               [path moveToPoint:NSMakePoint(15 * s, 3 * s)];
                               [path lineToPoint:NSMakePoint(21 * s, 9 * s)];
                               [path lineToPoint:NSMakePoint(18 * s, 10 * s)];
                               [path lineToPoint:NSMakePoint(14 * s, 15 * s)];
                               [path lineToPoint:NSMakePoint(13 * s, 20 * s)];
                               [path lineToPoint:NSMakePoint(4 * s, 11 * s)];
                               [path lineToPoint:NSMakePoint(9 * s, 10 * s)];
                               [path lineToPoint:NSMakePoint(14 * s, 6 * s)];
                               [path closePath];
                               [path moveToPoint:NSMakePoint(9 * s, 15 * s)];
                               [path lineToPoint:NSMakePoint(3 * s, 21 * s)];
                               path.lineWidth = 1.4;
                               path.lineCapStyle = NSLineCapStyleRound;
                               path.lineJoinStyle = NSLineJoinStyleRound;
                               [[NSColor whiteColor] setStroke];
                               [path stroke];
                               return YES;
                           }];
    [img setTemplate:YES];
    return img;
}

@implementation SzPluginWindowController

- (void)dealloc {
    [self removeMonitors];
}

- (void)installTitlebarPinButton {
    if (!self.window) return;
    NSView *container = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 30, 24)];
    NSButton *btn = [[NSButton alloc] initWithFrame:NSMakeRect(2, 1, 22, 22)];
    btn.bordered = NO;
    btn.bezelStyle = NSBezelStyleShadowlessSquare;
    btn.image = createPinGlyphImage();
    btn.imagePosition = NSImageOnly;
    btn.imageScaling = NSImageScaleNone;
    btn.target = self;
    btn.action = @selector(togglePin:);
    btn.wantsLayer = YES;
    btn.layer.cornerRadius = 5.0;
    btn.accessibilityIdentifier = @"sz.plugin.pin";
    [container addSubview:btn];
    self.pinButton = btn;

    NSTitlebarAccessoryViewController *acc = [[NSTitlebarAccessoryViewController alloc] init];
    acc.view = container;
    acc.layoutAttribute = NSLayoutAttributeTrailing;
    [self.window addTitlebarAccessoryViewController:acc];
    [self updatePinButtonAppearance];
}

- (void)updatePinButtonAppearance {
    NSButton *btn = self.pinButton;
    if (!btn) return;
    if (self.pinned) {
        btn.contentTintColor = [NSColor whiteColor];
        btn.layer.backgroundColor = [NSColor colorWithSRGBRed:(0x38 / 255.0)
                                                        green:(0x38 / 255.0)
                                                         blue:(0x38 / 255.0)
                                                        alpha:1.0]
                                        .CGColor;
        btn.toolTip = @"Unpin";
        btn.accessibilityLabel = @"Unpin";
    } else {
        btn.contentTintColor = [NSColor colorWithSRGBRed:(0xAA / 255.0)
                                                   green:(0xAA / 255.0)
                                                    blue:(0xAA / 255.0)
                                                   alpha:1.0];
        btn.layer.backgroundColor = [NSColor clearColor].CGColor;
        btn.toolTip = @"Pin as floating window";
        btn.accessibilityLabel = @"Pin as floating window";
    }
}

- (void)togglePin:(id)sender {
    (void)sender;
    [self applyPinned:!self.pinned];
}

- (void)applyPinned:(BOOL)pinned {
    self.pinned = pinned;
    [self updatePinButtonAppearance];
    if (pinned) {
        [self removeMonitors];
    } else {
        [self installMonitors];
    }
}

- (void)scheduleMonitors {
    __weak SzPluginWindowController *weakSelf = self;
    dispatch_async(dispatch_get_main_queue(), ^{
        SzPluginWindowController *strongSelf = weakSelf;
        if (strongSelf && !strongSelf.pinned) {
            [strongSelf installMonitors];
        }
    });
}

- (void)installMonitors {
    if (self.pinned || !self.window || !self.window.isVisible || self.globalMonitor) return;
    __weak SzPluginWindowController *weakSelf = self;
    self.globalMonitor = [NSEvent
        addGlobalMonitorForEventsMatchingMask:(NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown)
                                      handler:^(NSEvent *event) {
                                          (void)event;
                                          [weakSelf dismissIfTransient];
                                      }];
    self.localMonitor = [NSEvent
        addLocalMonitorForEventsMatchingMask:(NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown)
                                     handler:^NSEvent *(NSEvent *event) {
                                         [weakSelf handleLocalClickInWindow:event.window];
                                         return event;
                                     }];
}

- (void)removeMonitors {
    if (self.globalMonitor) {
        [NSEvent removeMonitor:self.globalMonitor];
        self.globalMonitor = nil;
    }
    if (self.localMonitor) {
        [NSEvent removeMonitor:self.localMonitor];
        self.localMonitor = nil;
    }
}

- (void)handleLocalClickInWindow:(NSWindow *)clickedWindow {
    if (self.pinned || !self.window || !self.window.isVisible) return;
    if (!clickedWindow || clickedWindow == self.window) return;
    if (clickedWindow.parentWindow == self.window || clickedWindow.sheetParent == self.window ||
        self.window.attachedSheet == clickedWindow) {
        return;
    }
    if ([clickedWindow isKindOfClass:[NSSavePanel class]] ||
        [clickedWindow isKindOfClass:[NSColorPanel class]] ||
        [clickedWindow isKindOfClass:[NSFontPanel class]]) {
        return;
    }
    NSString *cls = NSStringFromClass([clickedWindow class]);
    if ([cls containsString:@"Menu"] || [cls containsString:@"Popover"]) return;
    [self dismissIfTransient];
}

- (void)dismissIfTransient {
    if (!self.pinned && self.window && self.window.isVisible) {
        [self.window close];
    }
}

- (void)windowWillClose:(NSNotification *)notification {
    (void)notification;
    [self removeMonitors];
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
    [self removeMonitors];
    if (self.window) {
        [self.window close];
    }
}

@end

static void configureAndShowPluginWindow(NSWindow *win, SzPluginWindowController *ctrl) {
    win.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    win.level = NSFloatingWindowLevel;
    win.hidesOnDeactivate = NO;
    win.collectionBehavior =
        (NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenAuxiliary);
    ctrl.window = win;
    win.delegate = ctrl;
    [ctrl installTitlebarPinButton];
    [win center];
    [win orderFrontRegardless];
    [win makeKeyAndOrderFront:nil];
    [ctrl scheduleMonitors];
}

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

    SzPluginWindowController *ctrl = [[SzPluginWindowController alloc] init];
    configureAndShowPluginWindow(win, ctrl);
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

    SzPluginWindowController *ctrl = [[SzPluginWindowController alloc] init];
    ctrl.vst3View = view;
    ctrl.vst3Frame = frame;
    configureAndShowPluginWindow(win, ctrl);
    return (__bridge_retained void *)ctrl;
}

extern "C" void sz_ui_close_window(void *window_handle) {
    if (!window_handle) return;
    SzPluginWindowController *ctrl = (__bridge_transfer SzPluginWindowController *)window_handle;
    [ctrl closeAndCleanup];
}
