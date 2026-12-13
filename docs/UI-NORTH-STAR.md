# Sound Zero · Rack + Matrix

**Owner-approved design · 13 December 2026 · Awaiting native implementation**

Start here for the next macOS UI task. The baseline is the native app at `a40df69`. This handoff records the approved experience. It does not change runtime behavior, audio contracts or the v1 specification.

## Pick up the work

> Implement the approved Rack + Matrix design in the native Sound Zero app. Read AGENTS.md and docs/UI-NORTH-STAR.md first. Open docs/rack-matrix.html and compare against docs/ui-reference/. Preserve the feature inventory in docs/design-audit.md. Read docs/UI-VERIFICATION.md and implement its feature journeys, expanded szctl coverage and regression tests alongside the UI. Follow the scope and decision guidance below. Implement and test the actual controls and audio behavior. Keep the approved reference intact.

1. Open [rack-matrix.html](rack-matrix.html) locally in a browser. From the project root on macOS, run `open docs/rack-matrix.html`. No server, network, packages, prior conversation or saved pins are needed. Both [typefaces and licenses](../app/Resources/Fonts/) ship in the checkout.
2. Use the HTML for interaction, the PNGs for visual comparison and this document for intent. Only the dark Sound Zero panel is product UI. Exclude the instructions, demo selector, reset and comment tools, feedback storage, review history and browser-specific layout. The sample devices, app list, slot catalog, meter values and opened drawers illustrate particular states.
3. Read [AGENTS.md](../AGENTS.md), [SPEC](SPEC.md), [ARCHITECTURE](ARCHITECTURE.md) and [DECISIONS](DECISIONS.md), especially D10–D14, D16, D18 and D19. The existing native behavior governs anything the simulation omits. Keep [the feature audit](design-audit.md) as a regression checklist. Its older layout descriptions are historical.
4. The [five alternatives](design-review.html) and [previous UI direction](UI-DIRECTION.md) are retained for context. Patch, Scenes, a separate Monitor page, a separate I/O & FX screen, a light theme and a new workspace window are outside the chosen design.

## Visual reference

| Rack · Phones mirrored, chain open | Matrix · Synth to Main selected |
| --- | --- |
| ![Rack with the Phones drawer and System expanded](ui-reference/rack.png) | ![Matrix with a mirrored column and independent route gain](ui-reference/matrix.png) |

Other local captures show [Main with two plug-ins](ui-reference/main.png), [device volume on speakers](ui-reference/speakers.png), [preset picker](ui-reference/picker.png), [Manage presets after selecting Reference](ui-reference/presets.png) and [Settings](ui-reference/settings.png). The captures use a 620 px panel plus an 8 px preview gutter on each side. Their full content height illustrates the layout. Keep the native panel within the available screen space.

**Visual rules.** A compact menu-bar panel for short visits alongside a DAW. Keep the dark, solid Mono · Red treatment, hairline separators, consistent row columns, restrained contrast and small corners. Use the existing [Theme.swift](../app/Sources/SoundZeroApp/Theme.swift) and the prototype CSS as references. Michroma is for the wordmark, Schibsted Grotesk for controls and tabular digits for readings. The prototype uses an 11 px wordmark, 13 px body, 14 px signal names, 11–12 px secondary text and roughly 58 px rows. White means active. Reserve red for clipping, blocked plug-ins and bypass or errors. Use the real app icons. Avoid decorative status dots, a “Live” label, glow, extra cards and duplicated controls.

## Approved behavior

### One panel, two views

- Rack opens first. Header order is pin, wordmark with latency / sample rate / dropout count, Rack and Matrix switch, gear. Retain the native menu-bar device icon with Main’s stereo peaks, pin and drag, stable top edge, transient dismissal, settings and first-run consent. Never select or start a real device just because the mock has one.
- Both views reflect one mix. Keep routes, gains, mirroring, volume, chains and monitoring consistent across switches. The common footer has a preset picker and global Bypass all. There is no I/O & FX button.
- Settings and Manage presets open in place. No Done buttons. Rack and Matrix go directly to that view. Escape dismisses the innermost open menu or search first, then returns from a subpanel to the previous mix. Preserve native transient-panel dismissal when no inner interaction is active.

### Rack

- Show Outputs first, hardware Inputs next, then System with its own app disclosure. Align vertical stereo peak meters, name and summary, level or mirror control, device or channel pair, inline + and chevron. Keep sliders horizontal. Preserve peak hold, click-to-clear, clipping, dimming and spoken readings.
- Main selects the device. Its drawer selects the output pair on multichannel hardware. The volume slider and Mac volume keys drive device volume only where the device exposes it. Interfaces show the disabled hollow thumb and “On device”. Hardware input gain stays on the interface. Preserve output fallback and wireless buffer restrictions.
- Keep + on Main and the first hardware input, including a way to add the first input when none exist. Add the next free pair. Respect unavailable pairs and the four-hardware-input limit. The hardware examples in the HTML are finite fixtures. Hide unavailable hardware sections and support every valid pair the real device offers. Added rows can be removed from their drawers. Main cannot be removed.
- Secondary outputs start with Mirror main checked. The checkbox alone controls mirroring. Omit “After Main”, “Stop mirroring” and redundant source controls. Feed Main after its chain through the secondary’s own chain. Unchecking restores the independent mix and its gains. Rechecking preserves that mix for later.
- System lists favorites and recently heard apps. Preserve the existing two-second activity indication, ten-second retention, individual meters, horizontal volume, zero to mute, and persistent stars. Routing sees one System source. No per-app routing or per-app chains.
- The name or chevron opens the row drawer. Show source toggles with dB values and Gain… for independent outputs, Main’s pair where applicable, the row’s chain, and output listening controls. Gain… opens Matrix for the corresponding output. The reference shows one signal drawer at a time with an independent System disclosure.
- Render plug-in slots and management directly in that drawer. Keep slot power, name, AU/VST3 format, ordering, removal, blocked and failed states, unblock, native editor and inline search. Selecting a plug-in opens its native editor while preserving the drawer. Keep drag and keyboard-accessible alternatives. Hide ordering controls when there is only one slot.
- Put one icon-only chain bypass directly below “Chain”, with a spoken name, state and tooltip. Show it only for nonempty chains. Removing the last slot clears stale chain bypass. Keep slot, chain and global bypass separate. No second text bypass button.
- ⌘K targets the open chain, otherwise the selected output or Main. From Matrix it opens Rack for the selected output. Preserve vendor/name search, arrow navigation, guarded Return and Escape. Keep native editor state and safe-mode handling.

### Matrix

- Show device and hardware volume above the grid. Source rows include System and hardware inputs. Columns are output pairs. Include labels and vertical meters on both axes. Highlight the selected output and cell. Mirrored columns show “Mirror main”, disabled dashes and no independent gain editor. Change mirroring in Rack.
- A + connects one source to one destination at **0 dB**, the maximum. Connected cells show the gain and a slim level indicator. Select a cell to expose one shared horizontal slider, value and Disconnect below the grid. No separate 0 dB button. Preserve the Rack source toggles as an alternative for enabling or disabling routes.
- Reference interaction is 1 dB per arrow step or 4 px of vertical drag. The slider covers −60 to 0 dB with Mute at the far left. Mute keeps the connection. Disconnect removes it. Reconnecting starts at unity. The demo’s −61 sentinel means silence, never an audible gain. Other routes from the same source must be unaffected.
- Below the grid, monitoring belongs to the selected output. Rack and Matrix share Stereo, Mono, Left, Right and Side. These are listening choices, independent of app attenuation, device volume and route gain. Switching views preserves the selected monitoring mode for each output.

### Presets and settings

- The footer name opens a small menu with Default, saved names, a current checkmark and Manage presets… at the end. Choosing a preset dismisses the menu. **Selecting a preset inside Manage presets applies it and keeps that panel open.** Update the checkmark and footer, retain keyboard focus and any partially typed new name. Repeated selections should let the owner compare presets in place.
- Default is a protected empty Main chain, available even with no saved presets. Clear Main’s chain bypass when empty. Preserve routing, per-route gains, other chains, device, app levels, monitoring and saved presets. Keep existing user data safe if a legacy preset happens to be named Default.
- Manage presets provides save changes, save as, duplicate and delete. Retain the modified marker, real plug-in state capture on save, and native preset and global bypass Shortcuts. A Main chain preset does not recall a routing scene.
- The gear preserves buffer and safety information, login launch, driver install/reinstall and status, diagnostics export, blocked plug-ins, uninstall with optional data removal, and quit. Preserve native error and consent flows, including restoration of system output.

## Implementation map for the next task

The following is a suggested sequence. The design is approved. The audio implementation and file format still need engineering decisions.

1. **Native shell and controls.** Start in [SoundZeroApp](../app/Sources/SoundZeroApp/). Read `PopoverView.swift`, `PanelController.swift`, `SignalRows.swift`, `OutputRow.swift`, `InputRows.swift`, `Controls.swift`, `ChainWell.swift`, `PluginSearch.swift`, `PresetFooter.swift` and `SettingsSection.swift`. Reuse the current SwiftUI, meter layers, pinning and lifecycle. Keep transient navigation in panel state and audio state in the existing store and reducer. Preserve accessibility, keyboard focus, reduced motion and current idle cost.
2. **Shared routing.** Trace `StoreCommands.swift`, `SoundZeroModels.swift` and `SoundZeroStore.swift` through [FFI](../crates/sz-ffi/src/) schema, command events and tick snapshots into [sz-model](../crates/sz-model/src/) and its reducer. Use stable input and output identities. Reuse SetOutputSource and SetOutputMirror. Existing OutputNode.sources is a list of input IDs. A checked route alone cannot encode attenuation. Ensure Default clears Main through the real command path.
3. **Per-connection gain.** Specify validated gain, mute, disconnect, mirroring, persistence and migration. Old connected routes must load at unity. Removing nodes must clean up gains. Follow the [graph compiler](../crates/sz-coreaudio/src/graph_compiler.rs) to [OutputFeed and the engine](../crates/sz-engine/src/lib.rs). Apply the gain to each processed source’s contribution before summing into its destination. Preserve independent fan-out, post-chain mirrors, real-time guarantees and the single hardware clock. Test smoothing and rapid changes. Keep device volume and per-app attenuation separate.
4. **Monitoring scope.** SPEC §3 explicitly defers alternate listening modes in v1. The HTML illustrates their UI with simulated levels. Before adding audio semantics, reconcile scope in SPEC and DECISIONS, including mono/side normalization, where monitoring sits relative to mirror and meter taps, and persistence. Document decisions on per-route attenuation too. Follow AGENTS for non-obvious changes. Keep existing product boundaries intact. Never ship pretend controls or copy the example meter math into DSP.
5. **Verification.** Follow the [feature map and verification plan](UI-VERIFICATION.md) for agent navigation, CLI coverage, audio assertions and visual regression checks. Add behavior tests at the lowest appropriate layer. Run `./tools/gate.sh` with no skipped checks. Use [the native accessibility audit](../tools/verify/ax_audit.swift) on an unlocked test Mac with the matching build. Compare the native panel with the captures and disclose hardware checks that could not run. Installing, restarting or replacing the owner’s daily audio setup is separate from this design handoff.

## Acceptance walkthrough

- Start with a consumer output. Exercise device volume, keyboard changes, System disclosure, a muted app, a favorite and idle app retention. Switch to a multichannel interface and verify hardware-only level controls.
- Add and remove inputs and outputs, including first and last. Check pair collisions and limits. Toggle Mirror main twice and verify that the independent mix returns. Ensure a mirrored output still runs its own effects.
- Open an empty chain, add two slots, reorder them, open an editor, bypass independently, then remove both. Verify the chain icon disappears. Exercise blocked recovery, keyboard search and cancellation.
- Send one source to two outputs. Alter only one connection, inspect it in Rack, mute, disconnect and reconnect. Verify the other signal with audio tests. Check migration from old saved state, an unavailable device, rapid edits, reopen and restart.
- Choose Default, save a named Main chain, duplicate, switch repeatedly inside Manage presets with a draft name, delete the last saved item, and recall Default again. Check both footers, Settings, Esc and the absence of Done buttons.
- Test long names, many rows and columns, available screen height, keyboard and VoiceOver, clip and bypass states, error handling, sleep, unplug and recovery. No review toolbar, hard-coded demo state or mock interaction belongs in the native app.
