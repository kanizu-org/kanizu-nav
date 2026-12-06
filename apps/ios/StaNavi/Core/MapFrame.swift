import CoreGraphics

/// One frame's report: `KnzFrameOut` plus the label records, copied out of
/// the reused label buffer so SwiftUI can draw it. Built in `Knz.swift`.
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
    }

    var pacing: Pacing
    var activeFloor: Int
    var viewMode: UInt8
    var surfaceStatus: SurfaceStatus
    var packageGeneration: UInt64
    var position: PositionAnchor?
    var labels: [LabelAnchor]

    var is3D: Bool { viewMode == MapFrame.viewOblique3D }

    static let viewPlan2D: UInt8 = 0
    static let viewOblique3D: UInt8 = 1

    static let labelSelected: UInt8 = 0x01
    static let labelFloorTag: UInt8 = 0x02

    static let positionPresent: UInt8 = 0x01
    static let positionFloorShown: UInt8 = 0x02
    static let positionHasHeading: UInt8 = 0x04
    static let positionFloorLocked: UInt8 = 0x08
    static let positionOnScreen: UInt8 = 0x10
}
