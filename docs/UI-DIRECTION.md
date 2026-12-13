# Sound Zero — UI Direction (Complete Overhaul)

**Historical only.** D12 superseded this direction on 2026-12-11. Use the [approved Rack + Matrix North Star](UI-NORTH-STAR.md) for new work.

## 1. What we are leaving behind

The previous design was a dark-only, custom-drawn JUCE console of vertical channel strips plus a slide-over detail drawer. It looked like a miniature mixing board, required bespoke drawing code for every widget, and grew into a 3,400-line UI file.

## 2. The new direction

### Visual & platform philosophy
- **Native macOS 15+ SwiftUI**, following Apple Human Interface Guidelines.
- **Adaptive Light & Dark mode** using standard macOS materials, vibrancy, semantic colors, SF Symbols, and native controls.
- **Menu-bar first**: everyday operations (status, preset switch, global/output bypass, quick level glance, open workspace) happen cleanly in a focused menu-bar popover without opening a window.
- **Zero custom UI chrome unless audio demands it**: custom rendering is reserved strictly for crisp, GPU-light peak/LUFS level meters and horizontal signal-flow connectors.

### Workspace layout: Compact horizontal signal-flow
Instead of vertical mixer strips, the main window reads left-to-right the exact way audio flows:

```
┌─────────────────────────────────────────────────────────────────────────┐
│  ● Sound Zero  │  Preset: Studio Monitors ▾  │  48 kHz · 64 smp · 2.0ms │  [Bypass]  [⚙]
├─────────────────────────────────────────────────────────────────────────┤
│  INPUTS                 SIGNAL CHAINS                   OUTPUTS         │
│                                                                         │
│  ┌──────────────┐     ┌─────────────────────────┐     ┌──────────────┐  │
│  │ System Audio │────►│ [Room EQ] → [Limiter] + │────►│ Primary 1/2  │  │
│  │   ▬ -14 dB   │  │  └─────────────────────────┘     │ Babyface     │  │
│  └──────────────┘  │                                  │  ▬ -16 LUFS  │  │
│                    │  ┌─────────────────────────┐     ├──────────────┤  │
│  ┌──────────────┐  └─►│ (Unprocessed / Add +)   │────►│ Analyzer 5/6 │  │
│  │ Mic / In 1-2 │────►│ [De-esser] → [Comp]   + │──┐  │ Babyface     │  │
│  │   ▬ -28 dB   │     └─────────────────────────┘  │  │  [Bypass]    │  │
│  └──────────────┘                                  ▼  └──────────────┘  │
└─────────────────────────────────────────────────────────────────────────┘
```

### Core interaction principles
1. **Left-to-right mental model:** Inputs on the left, ordered plug-in chain pills in the middle, outputs on the right. What you see is literally the immutable graph running in `sz-engine`.
2. **Direct manipulation:** Click a plug-in pill to open its native AU/VST3 editor window (`NSView`), toggle its power dot to bypass the slot, drag to reorder, click `+` to insert.
3. **Calm status, unmistakable faults:** Normal flow shows a subtle indicator and live latency/rate readout. Bypass, crashed/blocked plug-ins, or missing devices surface clear semantic status badges (never color alone — always icon + label).
4. **Thin, stateless UI:** SwiftUI renders immutable snapshots from `sz-model` via `sz-ffi` and dispatches typed `Command`s. No business logic or audio state lives in views.
5. **Accessibility by default:** Native SwiftUI controls give VoiceOver, keyboard navigation, Dynamic Type, and Reduce Motion for free; custom meters expose structured accessibility values.
