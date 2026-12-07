import CoreGraphics

/// One frame's report: `KnzFrameOut` plus the label records, copied out of
/// the reused label buffer so SwiftUI can draw it. Built in `Knz.swift`.
/// Records flagged `KNZ_LABEL_MARKER` (ABI 3) are the shell's own markers and
/// come apart from the catalog labels: their ids are the shell's.
struct MapFrame: Equatable {
    /// `KNZ_PACING_*`: how soon to draw again.
    enum Pacing: UInt8 {
        /// Nothing moves: pause the display link until the next input.
        case idle = 0
        /// Route chevrons flow, or a frame is still owed: 30 fps.
        case slow = 1
        /// Camera or storeys animating: every refresh.
        case full = 2
    }

    /// `KNZ_SURFACE_*`.
    enum SurfaceStatus: UInt8 {
        case presented = 0
        /// No surface, zero-sized, suspended or occluded: not an error.
        case skipped = 1
        /// Detach, then attach a new surface.
        case lost = 2
    }

    /// `KnzLabelAnchor`: where to draw catalog label `labelId`, in points.
    struct LabelAnchor: Equatable {
        var labelId: Int
        var tier: UInt8
        var flags: UInt8
        var x: CGFloat
        var y: CGFloat
        /// Opacity, `0...1`: set by `LabelFader` as the label comes and goes.
        var alpha: CGFloat = 1

        var selected: Bool { flags & MapFrame.labelSelected != 0 }
        var floorTag: Bool { flags & MapFrame.labelFloorTag != 0 }
        var degradeLevel: UInt8 { (flags & MapFrame.labelDegradeMask) >> MapFrame.labelDegradeShift }
        var leaving: Bool { flags & MapFrame.labelLeaving != 0 }
        var routeFloor: Bool { flags & MapFrame.labelRouteFloor != 0 }
        var stickyTier: UInt8 { tier & MapFrame.labelTierMask }
        var stickySide: UInt8 { (tier & MapFrame.labelSideMask) >> MapFrame.labelSideShift }
    }

    /// A marker set with `map.set_markers` or `map.set_result_set`, on show this frame: `id` is the shell's own (or catalog `labelId` for result pins), `markerClass` a `marker*`.
    struct MarkerAnchor: Equatable {
        var id: Int
        var markerClass: UInt8
        var x: CGFloat
        var y: CGFloat
        var selected: Bool = false

        var key: Int { (Int(markerClass) << 24) ^ id }
    }

    /// `KnzPositionAnchor`, present only when the session has an estimate.
    struct PositionAnchor: Equatable {
        var flags: UInt8
        var tier: UInt8
        var floor: UInt8
        var x: CGFloat
        var y: CGFloat
        var accuracyRadius: CGFloat
        /// Radians clockwise from straight up; nil without a heading.
        var headingScreenRad: CGFloat?
        var accuracyM: Float
        var seq: UInt64

        var floorShown: Bool { flags & MapFrame.positionFloorShown != 0 }
        var onScreen: Bool { flags & MapFrame.positionOnScreen != 0 }
        var stale: Bool { flags & MapFrame.positionStale != 0 }
    }

    var pacing: Pacing
    var activeFloor: Int
    var viewMode: UInt8
    var surfaceStatus: SurfaceStatus
    var packageGeneration: UInt64
    var position: PositionAnchor?
    var labels: [LabelAnchor]
    var markers: [MarkerAnchor] = []
    /// `KNZ_LOAD_STAGE_*` progressive 2D-first load stage (ABI 4).
    var loadStage: UInt8 = MapFrame.loadStageComplete
    /// True once `activeFloor`'s 3D mesh is resident on the GPU (ABI 4).
    var activeFloor3D: Bool = true
    var readyFloorsCount: Int = 0
    var totalFloorsCount: Int = 0
    var floors3dMask: UInt32 = 0
    var floorsPlanMask: UInt32 = 0
    /// `0.0...1.0` progressive 3D ease for `activeFloor` (ABI 4).
    var loadI: Float = 1.0
    /// `KNZ_PIP_*` live 3D cutaway PiP status flags (ABI 5).
    var pipFlags: UInt32 = 0
    /// Active transition index framed in the cutaway PiP, or `MapFrame.pipNone` (ABI 5).
    var pipTransitionIndex: UInt32 = MapFrame.pipNone

    var is3D: Bool { viewMode == MapFrame.viewOblique3D }
    var pipActive: Bool { pipFlags & MapFrame.pipFlagActive != 0 }
    var pipReady: Bool { pipFlags & MapFrame.pipFlagReady != 0 }
    var pipElevator: Bool { pipFlags & MapFrame.pipFlagElevator != 0 }
    var pipCachedHit: Bool { pipFlags & MapFrame.pipFlagCachedHit != 0 }

    static let viewPlan2D: UInt8 = 0
    static let viewOblique3D: UInt8 = 1

    static let pipFlagActive: UInt32 = 0x01
    static let pipFlagReady: UInt32 = 0x02
    static let pipFlagElevator: UInt32 = 0x04
    static let pipFlagCachedHit: UInt32 = 0x08
    static let pipNone: UInt32 = 0xFFFF_FFFF

    static let loadStage0Active2D: UInt8 = 0
    static let loadStage1Plans: UInt8 = 1
    static let loadStage2Meshes: UInt8 = 2
    static let loadStageComplete: UInt8 = 3

    static let labelSelected: UInt8 = 0x01
    static let labelFloorTag: UInt8 = 0x02
    static let labelMarker: UInt8 = 0x04

    /// 4-level degradation cascade (flags bits 3-4).
    /// Note: `degradeFull..degradeDot` are post-shift values (`(flags & labelDegradeMask) >> labelDegradeShift`),
    /// unlike the pre-shifted C macros `KNZ_LABEL_DEGRADE_*` in `knz_ffi.h`.
    static let labelDegradeMask: UInt8 = 0x18
    static let labelDegradeShift: UInt8 = 3
    static let degradeFull: UInt8 = 0
    static let degradeName: UInt8 = 1
    static let degradeIcon: UInt8 = 2
    static let degradeDot: UInt8 = 3

    static let labelLeaving: UInt8 = 0x20
    static let labelRouteFloor: UInt8 = 0x40

    /// 4 sticky sides (tier bits 6-7).
    /// Note: `sideRight..sideBottom` are post-shift values (`(tier & labelSideMask) >> labelSideShift`),
    /// unlike the pre-shifted C macros `KNZ_LABEL_SIDE_*` in `knz_ffi.h`.
    /// Always mask raw `tier` with `labelTierMask` (`stickyTier`) before comparing tier or marker class.
    static let labelTierMask: UInt8 = 0x3F
    static let labelSideMask: UInt8 = 0xC0
    static let labelSideShift: UInt8 = 6
    static let sideRight: UInt8 = 0
    static let sideLeft: UInt8 = 1
    static let sideTop: UInt8 = 2
    static let sideBottom: UInt8 = 3

    /// `KNZ_MARKER_*`: a marker record's class, carried where a label's tier goes.
    static let markerDesignatedPoint: UInt8 = 0
    static let markerTransitionNext: UInt8 = 1
    static let markerTransitionBack: UInt8 = 2
    static let markerResultPin: UInt8 = 3
    static let markerSavedSpot: UInt8 = 4

    /// Splits a frame's records into catalog labels and the shell's markers, each in the order reported.
    static func partition(_ records: [LabelAnchor]) -> (labels: [LabelAnchor], markers: [MarkerAnchor]) {
        var labels: [LabelAnchor] = []
        var markers: [MarkerAnchor] = []
        labels.reserveCapacity(records.count)
        for record in records {
            if record.flags & labelMarker != 0 {
                markers.append(
                    MarkerAnchor(
                        id: record.labelId,
                        markerClass: record.stickyTier,
                        x: record.x,
                        y: record.y,
                        selected: record.flags & labelSelected != 0
                    )
                )
            } else {
                labels.append(record)
            }
        }
        return (labels, markers)
    }

    static let positionPresent: UInt8 = 0x01
    static let positionFloorShown: UInt8 = 0x02
    static let positionHasHeading: UInt8 = 0x04
    static let positionFloorLocked: UInt8 = 0x08
    static let positionOnScreen: UInt8 = 0x10
    static let positionStale: UInt8 = 0x20
}
