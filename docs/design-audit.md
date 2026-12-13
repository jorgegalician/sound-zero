# Sound Zero design review · feature audit

**Implementation handoff** · Read the [approved North Star](UI-NORTH-STAR.md) first. Use the inventory here to preserve native features. The five-concept study below predates the final layout. In particular, System owns the app list, row drawers replace I/O & FX, and choosing a preset in Manage presets keeps that panel open.

**Current iteration** · [Rack and Matrix](rack-matrix.html) combines the two selected views. The inventory below describes the earlier five concepts. In the revised prototype, use the + buttons in Rack for new pairs and expand a row to edit its plug-ins, change Main’s channel pair or remove an added row. Mirror main controls whether a secondary output uses Main’s mix. Matrix keeps the per-route gain slider with 0 dB at its right edge. Both footers retain presets and global bypass.

The power icon beneath Chain bypasses that row’s plug-ins. It disappears when the chain is empty. The footer menu in either view recalls a saved Main preset or clears Main’s plug-ins with Default. Manage presets opens the save, duplicate and delete controls. Default stays available even if all saved presets are deleted.

The baseline is the macOS panel at `a40df69`. I checked the SwiftUI views, their commands and the native policies against the [interactive concepts](design-review.html). The older workspace sketch in UI-DIRECTION is superseded by [D12–D19](DECISIONS.md). This review proposes changes to the panel only. The driver, audio engine, CLI, Shortcuts and stored settings keep their current contracts.

## What the first pass missed

| Concept | Main risk in the first version | Revised design |
| --- | --- | --- |
| Matrix | The grid displaced device and app volume. It also suggested that every output always takes independent inputs. | Volume stays above the grid. A mirrored column names its source and disables direct routing. |
| Rack | App sliders were hidden in one row. The main slider, app stars, hardware input editing and full chains were absent. | Keep app volume visible by default. Choose an input or click a chain to open its controls. |
| Patch | Wires showed direct routes only. There was no way to change channel pairs or manage plug-ins. | Dashed connections mark mirrors. The selected source opens its chain. I/O & FX handles both ends. |
| Monitor | Large horizontal meters displaced ordinary controls and implied a second level control. | Vertical L/R meters share the same device and app controls. Listening modes belong to the selected pair. |
| Scenes | Routing recall could be confused with today's Main chain presets. | Keep the preset menu in the footer. Preview route changes separately and block recall when a required pair is absent. |

## Current feature inventory

The same controls appear in all five concepts. The prototype uses an example interface with four input and four output pairs. Real hardware determines availability. The rows below also specify native behavior to retain when implementing a chosen design.

| Native source | What to keep | Where to check |
| --- | --- | --- |
| [OutputRow](../app/Sources/SoundZeroApp/OutputRow.swift), [Controls](../app/Sources/SoundZeroApp/Controls.swift) | Output device and pair selection, horizontal percentage slider, 5% keyboard steps and macOS volume keys. The slider drives only the device's own volume. No digital gain on a pro interface. | Main at the top. Switch Fireface to MacBook Speakers or AirPods. Fireface shows a disabled hollow thumb. Hardware keys remain native. |
| [InputRows](../app/Sources/SoundZeroApp/InputRows.swift), [app list](../crates/sz-model/src/app_list.rs) | System audio, individual app icons and stereo meters, attenuation and mute at zero, persistent favorites. A playing app stays bright for two seconds and listed for ten seconds after activity. | Apps opens by default. The two example apps use illustrative icons and fixed activity. Changing their sliders updates the sample meters. Real discovery, timing and persistence stay native. |
| [InputRows](../app/Sources/SoundZeroApp/InputRows.swift), [OutputRow](../app/Sources/SoundZeroApp/OutputRow.swift) | Add and remove hardware pairs on one interface, including the first input. Up to four hardware inputs. Exclude occupied pairs. Input gain belongs to hardware. Keep Main, independently assigned sources, and the option for a secondary output to receive Main after its plug-ins and then run its own chain. | I/O & FX → choose a row, pair or source. New secondary outputs start with Mirror main checked. Removing Main is unavailable. |
| [ChainWell](../app/Sources/SoundZeroApp/ChainWell.swift), [PluginSearch](../app/Sources/SoundZeroApp/PluginSearch.swift), [search policy](../app/Sources/SoundZeroApp/UIPolicies.swift) | Hardware input and output AU/VST3 chains, format, vendor search, ⌘K, arrow selection, guarded Return, Escape, drag ordering, editor, bypass, removal, failure and safe-mode recovery. | I/O & FX → Add plug-in. Tape models a blocked plug-in. Use the power icon, drag handle, arrows or remove control. Native editor windows, slot context menus, actual scanning, load failures and crash recovery stay native. |
| [PresetFooter](../app/Sources/SoundZeroApp/PresetFooter.swift), [StoreCommands](../app/Sources/SoundZeroApp/StoreCommands.swift) | Main presets with save, save as, recall, duplicate, delete and modified state. Compare plug-in identity, order and bypass, capture editor state on save. Preserve global and independent chain and slot bypass. | Footer → preset name or Bypass all. I/O & FX → chain or slot. The prototype stores example chains in memory. |
| [StereoMeter](../app/Sources/SoundZeroApp/StereoMeter.swift), [MenuBarStatus](../app/Sources/SoundZeroApp/MenuBarStatus.swift) | Vertical stereo peaks, hold, click to clear, clip indication, dimming on bypass, accessible values. Keep the menu-bar device icon with Main's post-chain meter. | Click a panel meter. Sample levels illustrate orientation and reset. Native display timing, attack, decay, clip detection and the menu-bar item remain in the app. |
| [PopoverView](../app/Sources/SoundZeroApp/PopoverView.swift), [PanelController](../app/Sources/SoundZeroApp/PanelController.swift) | Pin and drag, transient dismissal, stable top edge, explicit first-run device selection and consent, missing driver, busy, connecting, unavailable output and error notices. Keep latency, rate and dropouts visible under normal operation. | Header and Demo selector. System windows, outside clicks, panel positioning and OS consent are native. No decorative running indicator. |
| [SettingsSection](../app/Sources/SoundZeroApp/SettingsSection.swift) | 32–512 sample buffer choices, wireless read-only buffer, safety offset, login launch, driver status and install/reinstall, dropout count and diagnostics export, unblock all, uninstall with optional data deletion, quit and restore output. | Gear. System actions explain their handoff without invoking macOS. |
| [Shortcuts](../app/Sources/SoundZeroApp/ShortcutsIntents.swift), [CLI](../crates/sz-ctl), [accessibility audit](../tools/verify/ax_audit.swift) | Keep preset and bypass intents, existing command surface, VoiceOver names and roles, keyboard operation and reduced motion. | No changes to these integrations. Recheck on macOS with real devices and the accessibility audit before shipping a native redesign. |

## Proposed additions

Matrix and Patch expose existing source selections in different ways. Mono, left, right and side listening, a dedicated loudness display and routing scenes are design proposals. Each demo scene changes only its listed routes. Per-app routing, independent device clocks and virtual microphone output remain outside this proposal.
