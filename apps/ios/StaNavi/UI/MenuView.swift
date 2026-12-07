import SwiftUI

/// The menu (`MenuDrawer.tsx` + `DemoWalkPanel.tsx`): language, the demo
/// walk simulator, and station data. On iOS it is a sheet over the station
/// sheet rather than a side drawer. Demo controls live here, never in the HUD.
struct MenuView: View {
    let store: StationStore
    let onClose: () -> Void

    var body: some View {
        let controller = store.controller
        let state = controller?.state ?? UiState()
        let lang = state.lang
        let navigation = state.phase.navigation
        NavigationStack {
            Form {
                Section(Str.language.get(lang)) {
                    // Each language named in itself, shaped with its own Han glyphs.
                    ForEach(Lang.allCases, id: \.self) { option in
                        Button {
                            store.setLang(option)
                        } label: {
                            HStack {
                                Text(option.autonym)
                                    .environment(\.locale, option.locale)
                                    .foregroundStyle(option == lang ? SnColor.brandInk : SnColor.ink)
                                Spacer()
                                if option == lang {
                                    Image(systemName: "checkmark").foregroundStyle(SnColor.brand)
                                }
                            }
                        }
                        .accessibilityAddTraits(option == lang ? [.isSelected] : [])
                        .accessibilityIdentifier("menu.language.\(option.bcp47)")
                    }
                }

                Section {
                    Toggle(Str.autoDemoWalk.get(lang), isOn: Binding(get: { state.autoWalk }, set: { controller?.setAutoWalk($0) }))
                        .tint(SnColor.brand)
                        .accessibilityIdentifier("menu.autowalk")
                    VStack(alignment: .leading) {
                        Text("\(Str.walkSpeed.get(lang))  ×\(String(format: "%.1f", state.walkSpeed))")
                            .font(SnText.callout)
                        Slider(
                            value: Binding(get: { state.walkSpeed }, set: { controller?.setSpeed($0) }),
                            in: DemoWalk.minSpeed...DemoWalk.maxSpeed,
                            step: 0.5
                        ) {
                            Text(Str.walkSpeed.get(lang))
                        }
                        .tint(SnColor.brand)
                        .accessibilityValue("×\(String(format: "%.1f", state.walkSpeed))")
                        .accessibilityIdentifier("menu.speed")
                    }
                    if let navigation {
                        let label = navigation.arrived ? Str.replay : navigation.walk.playing ? Str.pause : Str.resume
                        Button(label.get(lang)) { controller?.setPlaying(!navigation.walk.playing) }
                            .accessibilityIdentifier("menu.playpause")
                    } else {
                        Text(Str.demoWalkStartHint.get(lang)).font(SnText.caption).foregroundStyle(SnColor.ink3)
                    }
                    // A previewed route was planned from where the traveller stood, and a map tap means nothing
                    // in a preview: the start point only moves from the plain station view.
                    let startLocked = navigation != nil || state.phase.preview != nil || state.phase.mapPick != nil
                    Button(Str.moveStartPoint.get(lang)) {
                        controller?.armTeleport()
                        onClose()
                    }
                    .disabled(startLocked)
                    .accessibilityIdentifier("menu.teleport")
                    Button(Str.resetStartPoint.get(lang)) { controller?.resetHome() }
                        .disabled(startLocked)
                        .accessibilityIdentifier("menu.resetHome")
                } header: {
                    Text(Str.demoWalkSimulator.get(lang))
                } footer: {
                    Text(Str.demoWalkHint.get(lang))
                }

                Section {
                    ForEach(VoicePreference.allCases, id: \.self) { option in
                        Button {
                            controller?.setVoicePref(option)
                        } label: {
                            HStack {
                                Text(option.label.get(lang))
                                    .foregroundStyle(option == state.voicePref ? SnColor.brandInk : SnColor.ink)
                                Spacer()
                                if option == state.voicePref {
                                    Image(systemName: "checkmark").foregroundStyle(SnColor.brand).accessibilityHidden(true)
                                }
                            }
                        }
                        .accessibilityAddTraits(option == state.voicePref ? [.isSelected] : [])
                        .accessibilityIdentifier("menu.voice.\(option.rawValue)")
                    }
                    Toggle(Str.haptics.get(lang), isOn: Binding(get: { state.hapticsEnabled }, set: { controller?.setHapticsEnabled($0) }))
                        .tint(SnColor.brand)
                        .accessibilityIdentifier("menu.haptics")
                    if state.hapticsEnabled {
                        Toggle(Str.prepareHaptics.get(lang), isOn: Binding(get: { state.prepareHaptics }, set: { controller?.setPrepareHaptics($0) }))
                            .tint(SnColor.brand)
                            .accessibilityIdentifier("menu.prepareHaptics")
                    }
                } header: {
                    Text(Str.voiceGuidance.get(lang))
                } footer: {
                    if state.voicePref == .auto {
                        let headphones = controller?.isHeadphonesConnectedNow ?? false
                        Text((headphones ? Str.headphonesAlerts : Str.speakerMuted).get(lang))
                    }
                }

                Section {
                    Toggle(Str.liveSensors.get(lang), isOn: Binding(get: { state.liveSensorsEnabled }, set: { controller?.setLiveSensorsEnabled($0) }))
                        .tint(SnColor.brand)
                        .accessibilityIdentifier("menu.liveSensors")
                    Toggle(Str.tripRecording.get(lang), isOn: Binding(get: { state.tripRecordingEnabled }, set: { controller?.setTripRecordingEnabled($0) }))
                        .tint(SnColor.brand)
                        .accessibilityIdentifier("menu.tripRecording")
                } header: {
                    Text(Str.liveSensors.get(lang))
                } footer: {
                    Text(Str.tripRecordingHint.get(lang))
                }

                Section {
                    ForEach(store.packages) { entry in
                        Button {
                            store.open(entry)
                            onClose()
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(entry.title).foregroundStyle(entry == store.current ? SnColor.brandInk : SnColor.ink).lineLimit(1)
                                    Text((entry.bundled ? Str.bundled : Str.onDevice).get(lang)).font(SnText.caption).foregroundStyle(SnColor.ink3)
                                }
                                Spacer()
                                if entry == store.current {
                                    Image(systemName: "checkmark").foregroundStyle(SnColor.brand).accessibilityHidden(true)
                                }
                            }
                        }
                        .accessibilityAddTraits(entry == store.current ? .isSelected : [])
                        .accessibilityIdentifier("menu.package.\(entry.title)")
                    }
                } header: {
                    Text(Str.dataPackage.get(lang))
                } footer: {
                    VStack(alignment: .leading, spacing: SnSpace.s1) {
                        if store.current?.bundled == true { Text(Str.synthetic.get(lang)) }
                        Text(Str.documentsHint.get(lang))
                        Text("\(Str.coreInfo.get(lang)): knz-ffi ABI \(store.abiVersion)")
                    }
                }
            }
            .navigationTitle(Str.appName.get(lang))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(Str.done.get(lang), action: onClose)
                        .accessibilityIdentifier("menu.done")
                }
            }
        }
    }
}
