import SwiftUI
import UniformTypeIdentifiers

/// The menu (`MenuDrawer.tsx` + `DemoWalkPanel.tsx`): language, station choice, voice & haptics
/// guidance, About & Legal information, and (in debug builds only) Developer tools.
/// On iOS it is a sheet over the station sheet rather than a side drawer.
struct MenuView: View {
    let store: StationStore
    let onClose: () -> Void
    var onRequestTutorial: () -> Void = {}
    var isDebugBuild: Bool = AboutContent.isCurrentBuildDebug
    @State private var pickingSidecar = false
    @State private var shareItem: ShareTraceItem?

    var body: some View {
        let controller = store.controller
        let state = controller?.state ?? UiState()
        let lang = state.lang
        let menuConfig = AboutContent.menuSections(isDebugBuild: isDebugBuild, lang: lang)
        let licences = AboutContent.loadLicences()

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

                // Every build: riders pick the station here.
                if !store.packages.isEmpty {
                    stationsSection(state: state, lang: lang)
                }

                Section(MySpotStrings.mySpots.get(lang)) {
                    Button {
                        controller?.openMySpots()
                        onClose()
                    } label: {
                        HStack {
                            Image(systemName: state.mySpots.isEmpty ? "star" : "star.fill")
                                .foregroundStyle(state.mySpots.isEmpty ? SnColor.ink3 : SnColor.star)
                                .accessibilityHidden(true)
                            Text(MySpotStrings.mySpots.get(lang))
                                .foregroundStyle(SnColor.ink)
                            Spacer()
                            if !state.mySpots.isEmpty {
                                Text("\(state.mySpots.count)")
                                    .font(SnText.callout)
                                    .foregroundStyle(SnColor.ink3)
                            }
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SnColor.ink3)
                                .accessibilityHidden(true)
                        }
                    }
                    .accessibilityIdentifier("menu.mySpots")
                }

                if state.station != nil {
                    Section {
                        Button(PlaceContentStrings.load.get(lang)) { pickingSidecar = true }
                            .foregroundStyle(SnColor.brand)
                            .accessibilityIdentifier("menu.placeContent.load")
                        if state.placeContent.loaded {
                            Button(PlaceContentStrings.clear.get(lang), role: .destructive) { store.clearSidecar() }
                                .accessibilityIdentifier("menu.placeContent.clear")
                        }
                    } header: {
                        Text(PlaceContentStrings.section.get(lang))
                    } footer: {
                        if state.placeContent.loaded {
                            Text(PlaceContentStrings.loaded(state.placeContent.records.count).get(lang))
                        }
                    }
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
                        VStack(alignment: .leading, spacing: SnSpace.s2) {
                            Text(Str.feelTurnPatterns.get(lang))
                                .font(SnText.caption)
                                .foregroundStyle(SnColor.ink3)
                            HStack(spacing: SnSpace.s2) {
                                Button {
                                    controller?.previewHaptic("turn_left")
                                } label: {
                                    Label(Str.testTurnLeft.get(lang), systemImage: "arrow.turn.up.left")
                                        .frame(maxWidth: .infinity)
                                }
                                .buttonStyle(SnButtonStyle(kind: .soft))
                                .accessibilityLabel("\(Str.feelTurnPatterns.get(lang)): \(Str.testTurnLeft.get(lang))")
                                .accessibilityIdentifier("menu.haptics.testLeft")
                                Button {
                                    controller?.previewHaptic("turn_right")
                                } label: {
                                    Label(Str.testTurnRight.get(lang), systemImage: "arrow.turn.up.right")
                                        .frame(maxWidth: .infinity)
                                }
                                .buttonStyle(SnButtonStyle(kind: .soft))
                                .accessibilityLabel("\(Str.feelTurnPatterns.get(lang)): \(Str.testTurnRight.get(lang))")
                                .accessibilityIdentifier("menu.haptics.testRight")
                            }
                        }
                        .padding(.vertical, SnSpace.s1)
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
                    Button {
                        onRequestTutorial()
                    } label: {
                        HStack {
                            Text(Str.howToUse.get(lang))
                                .foregroundStyle(SnColor.ink)
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SnColor.ink3)
                                .accessibilityHidden(true)
                        }
                    }
                    .accessibilityIdentifier("menu.about.howToUse")

                    NavigationLink {
                        LegalDocumentView(document: AboutContent.legalDocument(.terms, lang: lang), lang: lang)
                    } label: {
                        Text(Str.termsOfUse.get(lang))
                    }
                    .accessibilityIdentifier("menu.about.terms")

                    NavigationLink {
                        LegalDocumentView(document: AboutContent.legalDocument(.privacy, lang: lang), lang: lang)
                    } label: {
                        Text(Str.privacyPolicy.get(lang))
                    }
                    .accessibilityIdentifier("menu.about.privacy")

                    NavigationLink {
                        LegalDocumentView(document: AboutContent.legalDocument(.contact, lang: lang), lang: lang)
                    } label: {
                        Text(Str.contactFeedback.get(lang))
                    }
                    .accessibilityIdentifier("menu.about.contact")

                    NavigationLink {
                        LicencesView(entries: licences, lang: lang)
                    } label: {
                        Text(Str.openSourceLicences.get(lang))
                    }
                    .accessibilityIdentifier("menu.about.licences")

                    HStack {
                        Text(Str.appVersion.get(lang))
                            .foregroundStyle(SnColor.ink)
                        Spacer()
                        Text(AboutContent.appVersionText())
                            .font(SnText.callout)
                            .foregroundStyle(SnColor.ink3)
                    }
                    .contentShape(Rectangle())
                    .onTapGesture {
                        controller?.onAppVersionTap()
                    }
                    .accessibilityIdentifier("menu.about.appVersion")

                    HStack {
                        Text(Str.contentVersion.get(lang))
                            .foregroundStyle(SnColor.ink)
                        Spacer()
                        Text(AboutContent.contentVersionText(station: state.station, lang: lang))
                            .font(SnText.callout)
                            .foregroundStyle(SnColor.ink3)
                            .lineLimit(1)
                    }
                    .accessibilityIdentifier("menu.about.contentVersion")
                } header: {
                    Text(Str.aboutSection.get(lang))
                } footer: {
                    if menuConfig.showMachineTranslationDisclosure {
                        VStack(alignment: .leading, spacing: SnSpace.s1) {
                            Text(Str.machineTranslationTitle.get(lang))
                                .font(SnText.caption)
                                .foregroundStyle(SnColor.ink2)
                            Text(Str.machineTranslationNotice.get(lang))
                        }
                        .accessibilityIdentifier("menu.about.machineTranslation")
                    }
                }

                if isDebugBuild || state.fieldToolsUnlocked {
                    fieldDiagnosticsSection(
                        state: state,
                        controller: controller,
                        lang: lang,
                        showDeveloper: menuConfig.showDeveloper
                    )
                }

                #if DEBUG
                if menuConfig.showDeveloper {
                    developerSection(state: state, controller: controller, navigation: state.phase.navigation, lang: lang)
                }
                #endif
            }
            .navigationTitle(Str.appName.get(lang))
            .navigationBarTitleDisplayMode(.inline)
            // A sidecar `.zip` of place content for the station on show, from Files.
            .fileImporter(isPresented: $pickingSidecar, allowedContentTypes: [.zip]) { result in
                if case .success(let url) = result { store.importSidecar(url) }
            }
            .background(
                Color.clear.sheet(item: $shareItem) { item in
                    ShareSheetView(activityItems: [item.url])
                }
            )
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(Str.done.get(lang), action: onClose)
                        .accessibilityIdentifier("menu.done")
                }
            }
        }
    }

    @ViewBuilder
    private func stationsSection(state: UiState, lang: Lang) -> some View {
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
            if state.station != nil, store.current?.bundled == true {
                Text(Str.synthetic.get(lang))
            }
        }
    }

    @ViewBuilder
    private func fieldDiagnosticsSection(
        state: UiState,
        controller: StationController?,
        lang: Lang,
        showDeveloper: Bool
    ) -> some View {
        let lastTraceURL: URL? = {
            guard let path = state.lastFieldTracePath,
                  FileManager.default.fileExists(atPath: path) else {
                return nil
            }
            return URL(fileURLWithPath: path)
        }()

        Section {
            if !showDeveloper {
                Toggle(
                    Str.liveSensors.get(lang),
                    isOn: Binding(
                        get: { state.liveSensorsEnabled },
                        set: { controller?.setLiveSensorsEnabled($0) }
                    )
                )
                .tint(SnColor.brand)
                .accessibilityIdentifier("menu.fieldTrace.liveSensors")
            }

            Toggle(
                Str.recordFieldTrace.get(lang),
                isOn: Binding(
                    get: { state.fieldTraceRecording },
                    set: { enabled in
                        if enabled {
                            controller?.setFieldTraceRecording(true)
                        } else if let url = controller?.setFieldTraceRecording(false, triggerShareOnStop: false) {
                            shareItem = ShareTraceItem(url: url)
                        }
                    }
                )
            )
            .tint(SnColor.brand)
            .accessibilityIdentifier("menu.fieldTrace.toggle")

            if let lastTraceURL {
                Button(Str.exportLastTrace.get(lang)) {
                    shareItem = ShareTraceItem(url: lastTraceURL)
                }
                .foregroundStyle(SnColor.brand)
                .accessibilityIdentifier("menu.fieldTrace.export")
            }
        } header: {
            Text(Str.fieldDiagnosticsSection.get(lang))
        } footer: {
            Text(Str.fieldTraceHint.get(lang))
        }
    }

    #if DEBUG
    @ViewBuilder
    private func developerSection(
        state: UiState,
        controller: StationController?,
        navigation: Navigation?,
        lang: Lang
    ) -> some View {
        let startLocked = navigation != nil || state.phase.preview != nil || state.phase.mapPick != nil
        let unreviewedKeys = AboutContent.unreviewedKeys(for: lang, isDebugBuild: isDebugBuild)

        Section {
            Group {
                Text(Str.demoWalkSimulator.get(lang))
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.ink3)
                Toggle(Str.autoDemoWalk.get(lang), isOn: Binding(get: { state.autoWalk }, set: { controller?.setAutoWalk($0) }))
                    .tint(SnColor.brand)
                    .accessibilityIdentifier("menu.autowalk")
                Toggle(Str.showDemoControls.get(lang), isOn: Binding(get: { state.showDemoControls }, set: { controller?.setShowDemoControls($0) }))
                    .tint(SnColor.brand)
                    .accessibilityIdentifier("menu.showDemoControls")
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
                Button(Str.moveStartPoint.get(lang)) {
                    controller?.armTeleport()
                    onClose()
                }
                .disabled(startLocked)
                .accessibilityIdentifier("menu.teleport")
                Button(Str.resetStartPoint.get(lang)) { controller?.resetHome() }
                    .disabled(startLocked)
                    .accessibilityIdentifier("menu.resetHome")
            }

            Group {
                Text(Str.liveSensors.get(lang))
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.ink3)
                Toggle(Str.liveSensors.get(lang), isOn: Binding(get: { state.liveSensorsEnabled }, set: { controller?.setLiveSensorsEnabled($0) }))
                    .tint(SnColor.brand)
                    .accessibilityIdentifier("menu.liveSensors")
                Toggle(Str.tripRecording.get(lang), isOn: Binding(get: { state.tripRecordingEnabled }, set: { controller?.setTripRecordingEnabled($0) }))
                    .tint(SnColor.brand)
                    .accessibilityIdentifier("menu.tripRecording")
            }

            NavigationLink {
                Q8InspectorView(lang: lang, keys: unreviewedKeys)
            } label: {
                HStack {
                    Text(Str.q8UnreviewedInspector.get(lang))
                    Spacer()
                    Text("\(unreviewedKeys.count)")
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.ink3)
                }
            }
            .accessibilityIdentifier("menu.developer.q8Inspector")
        } header: {
            Text(Str.developerSection.get(lang))
        } footer: {
            VStack(alignment: .leading, spacing: SnSpace.s1) {
                Text(Str.developerDebugOnlyHint.get(lang))
                Text(Str.demoWalkHint.get(lang))
                Text(Str.tripRecordingHint.get(lang))
                Text(Str.documentsHint.get(lang))
                Text("\(Str.coreInfo.get(lang)): knz-ffi ABI \(store.abiVersion)")
            }
        }
    }
    #endif
}
