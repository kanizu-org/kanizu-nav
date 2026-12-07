import Foundation
import QuartzCore
import os
// The only file that sees the C ABI. Implementation-only, and no declaration
// below names a C type, so the app module's interface (and the test bundles
// that import it) never needs the KnzFFI module.
@_implementationOnly import KnzFFI

/// Signpost intervals round the calls a frame makes, always on and cheap, for
/// profiling a device recording in Instruments (Points of Interest).
enum Signposts {
    static let map = OSSignposter(subsystem: "dev.kanizu.nav", category: .pointsOfInterest)
}

/// Anything that answers knz JSON calls: a session, a map, or a fake in tests.
protocol JSONCaller: AnyObject {
    /// `payload` is a JSON document, or empty for methods that take none. Returns the result JSON.
    func call(_ method: String, _ payload: String) throws -> String
}

/// A call into knz-ffi that returned KNZ_ERROR (1) or KNZ_PANIC (2), with the
/// library's `{"code", "message"}` error object.
struct KnzError: Error, LocalizedError, Equatable {
    static let errorStatus: Int32 = 1
    static let panicStatus: Int32 = 2

    let status: Int32
    let code: String
    let message: String

    init(status: Int32, json: Data) {
        let object = (try? JSONSerialization.jsonObject(with: json)) as? [String: Any]
        self.status = status
        code = object?["code"] as? String ?? (status == KnzError.panicStatus ? "panic" : "unknown")
        message = object?["message"] as? String ?? String(decoding: json, as: UTF8.self)
    }

    init(code: String, message: String) {
        status = KnzError.errorStatus
        self.code = code
        self.message = message
    }

    var errorDescription: String? { "\(code): \(message)" }
}

/// Swift handles over `knz_ffi.h` (ABI 5, feature `render`).
///
/// Every handle is closed exactly once: by `close()` when its owner decides
/// (the order matters for a map, see `MapHost`), or by `deinit` as a backstop.
/// A closed handle throws `closed` instead of reaching the library.
enum Knz {
    static var abiVersion: UInt32 { knz_abi_version() }

    /// How much of an archive `Package.init` hashes.
    enum Verify: UInt32 {
        case full = 0
        case index = 1
        case none = 2
    }

    fileprivate static func closed(_ what: String) -> KnzError {
        KnzError(code: "closed", message: "\(what) is closed")
    }

    /// The bytes of a buffer the library filled; the buffer is freed either way.
    fileprivate static func take(_ buffer: KnzBuffer) -> Data {
        defer { knz_buffer_free(buffer) }
        guard let bytes = buffer.ptr, buffer.len > 0 else { return Data() }
        return Data(bytes: bytes, count: buffer.len)
    }

    /// Runs a call that writes a `KnzBuffer`: its JSON on KNZ_OK, else the error it carries is thrown.
    fileprivate static func checked(_ body: (UnsafeMutablePointer<KnzBuffer>) -> KnzStatus) throws -> Data {
        var out = KnzBuffer()
        let status = body(&out)
        let data = take(out)
        guard status == 0 else { throw KnzError(status: status, json: data) }
        return data
    }

    fileprivate static func string(_ data: Data) -> String { String(decoding: data, as: UTF8.self) }

    /// An open `.knznav` package. Immutable and usable from any thread; it
    /// memory-maps the file, which must stay unmodified while open.
    final class Package: @unchecked Sendable {
        fileprivate private(set) var handle: OpaquePointer?
        /// The package info JSON returned by the open.
        let infoJSON: String

        init(path: String, verify: Verify = .full) throws {
            var opened: OpaquePointer?
            let info = try Knz.checked { knz_package_open(path, verify.rawValue, &opened, $0) }
            guard let opened else { throw KnzError(code: "open_failed", message: "no handle for \(path)") }
            handle = opened
            infoJSON = Knz.string(info)
        }

        /// `what`: "info" | "pois".
        func describe(_ what: String) throws -> String {
            let package = try live()
            return Knz.string(try Knz.checked { knz_package_describe(package, what, $0) })
        }

        fileprivate func live() throws -> OpaquePointer {
            guard let handle else { throw Knz.closed("package") }
            return handle
        }

        func close() {
            guard let handle else { return }
            self.handle = nil
            knz_package_free(handle)
        }

        deinit { close() }
    }

    /// A routing / guidance / positioning session. The library serialises its calls.
    final class Session: JSONCaller, @unchecked Sendable {
        fileprivate private(set) var handle: OpaquePointer?

        init(_ package: Package) throws {
            let packageHandle = try package.live()
            guard let session = knz_session_new(packageHandle) else {
                throw KnzError(code: "session_failed", message: "knz_session_new returned no session")
            }
            handle = session
        }

        func call(_ method: String, _ payload: String) throws -> String {
            guard let session = handle else { throw Knz.closed("session") }
            let bytes = Array(payload.utf8)
            let data = try bytes.withUnsafeBufferPointer { buffer in
                try Knz.checked { knz_session_call(session, method, buffer.baseAddress, buffer.count, $0) }
            }
            return Knz.string(data)
        }

        func close() {
            guard let handle else { return }
            self.handle = nil
            knz_session_free(handle)
        }

        deinit { close() }
    }

    /// `KnzViewport`: physical pixels, the scale, and the points other UI covers at each edge.
    struct Viewport: Equatable {
        var widthPx: UInt32
        var heightPx: UInt32
        var scale: Float
        var padTop: Float = 0
        var padRight: Float = 0
        var padBottom: Float = 0
        var padLeft: Float = 0
    }

    /// Room for the label records of one frame, reused frame after frame (no allocation per frame).
    final class LabelBuffer {
        let capacity: Int
        fileprivate let storage: UnsafeMutableRawPointer

        init(capacity: Int) {
            self.capacity = capacity
            let stride = MemoryLayout<KnzLabelAnchor>.stride
            storage = UnsafeMutableRawPointer.allocate(byteCount: max(1, capacity) * stride, alignment: MemoryLayout<KnzLabelAnchor>.alignment)
            storage.initializeMemory(as: UInt8.self, repeating: 0, count: max(1, capacity) * stride)
        }

        deinit { storage.deallocate() }
    }

    /// The map view of one package, mirroring one session's route and position.
    /// Its owner (`MapHost`) calls it from the main thread only, and closes it
    /// after the last frame.
    final class Map: JSONCaller, @unchecked Sendable {
        fileprivate private(set) var handle: OpaquePointer?
        /// `{"package_generation", "label_count", "view"}` from creation.
        let describeJSON: String

        init(package: Package, session: Session?) throws {
            var created: OpaquePointer?
            let packageHandle = try package.live()
            let sessionHandle = session?.handle
            let info = try Knz.checked { knz_map_new(packageHandle, sessionHandle, &created, $0) }
            guard let created else { throw KnzError(code: "map_failed", message: "knz_map_new returned no map") }
            handle = created
            describeJSON = Knz.string(info)
        }

        var isClosed: Bool { handle == nil }

        private func live() throws -> OpaquePointer {
            guard let handle else { throw Knz.closed("map") }
            return handle
        }

        private static func raw(_ viewport: Viewport) -> KnzViewport {
            KnzViewport(
                struct_size: UInt32(MemoryLayout<KnzViewport>.size),
                width_px: viewport.widthPx,
                height_px: viewport.heightPx,
                scale_factor: viewport.scale,
                pad_top_pt: viewport.padTop,
                pad_right_pt: viewport.padRight,
                pad_bottom_pt: viewport.padBottom,
                pad_left_pt: viewport.padLeft
            )
        }

        /// Attaches `layer`, which must stay alive until `detach()` or `close()` returns.
        @discardableResult
        func attach(layer: CAMetalLayer, viewport: Viewport) throws -> String {
            let map = try live()
            var raw = Map.raw(viewport)
            let pointer = Unmanaged.passUnretained(layer).toOpaque()
            return Knz.string(try Knz.checked { knz_map_attach_metal_layer(map, pointer, &raw, $0) })
        }

        /// Returns once the GPU is idle and the swapchain gone; the layer may be released after.
        func detach() {
            guard let handle else { return }
            knz_map_detach_surface(handle)
        }

        func setViewport(_ viewport: Viewport) throws {
            let map = try live()
            var raw = Map.raw(viewport)
            _ = try Signposts.map.withIntervalSignpost("set_viewport") {
                try Knz.checked { knz_map_set_viewport(map, &raw, $0) }
            }
        }

        /// `true` returns once the GPU is idle: call it before willResignActive returns.
        func setSuspended(_ suspended: Bool) {
            guard let handle else { return }
            knz_map_set_suspended(handle, suspended ? 1 : 0)
        }

        func gesture(cx: Float, cy: Float, panDx: Float, panDy: Float, zoom: Float, dAzimuth: Float, dTilt: Float) {
            guard let handle else { return }
            knz_map_gesture(handle, cx, cy, panDx, panDy, zoom, dAzimuth, dTilt)
        }

        /// Draws one frame and reports what it did. Labels land in `labels` and are copied out.
        func renderFrame(dt: Float, labels: LabelBuffer) throws -> MapFrame {
            let map = try live()
            var out = KnzFrameOut()
            out.struct_size = UInt32(MemoryLayout<KnzFrameOut>.size)
            var error = KnzBuffer()
            let records = labels.storage.bindMemory(to: KnzLabelAnchor.self, capacity: max(1, labels.capacity))
            let status = Signposts.map.withIntervalSignpost("render_frame") {
                knz_map_render_frame(map, dt, labels.capacity > 0 ? records : nil, labels.capacity, &out, &error)
            }
            let errorJSON = Knz.take(error)
            guard status == 0 else { throw KnzError(status: status, json: errorJSON) }
            let count = min(Int(out.visible_labels), labels.capacity)
            return MapFrame(out, labels: UnsafeBufferPointer(start: records, count: count))
        }

        func call(_ method: String, _ payload: String) throws -> String {
            let map = try live()
            let bytes = Array(payload.utf8)
            let data = try Signposts.map.withIntervalSignpost("map_call") {
                try bytes.withUnsafeBufferPointer { buffer in
                    try Knz.checked { knz_map_call(map, method, buffer.baseAddress, buffer.count, $0) }
                }
            }
            return Knz.string(data)
        }

        /// Detaches a surface still attached, then destroys the map.
        func close() {
            guard let handle else { return }
            self.handle = nil
            knz_map_free(handle)
        }

        deinit { close() }
    }
}

private extension MapFrame {
    init(_ out: KnzFrameOut, labels: UnsafeBufferPointer<KnzLabelAnchor>) {
        let p = out.position
        let position: PositionAnchor?
        if p.flags & MapFrame.positionPresent == 0 {
            position = nil
        } else {
            position = PositionAnchor(
                flags: p.flags,
                tier: p.tier,
                floor: p.floor,
                x: CGFloat(p.x_pt),
                y: CGFloat(p.y_pt),
                accuracyRadius: CGFloat(p.accuracy_radius_pt),
                headingScreenRad: p.flags & MapFrame.positionHasHeading != 0 ? CGFloat(p.heading_screen_rad) : nil,
                accuracyM: p.accuracy_m,
                seq: p.seq
            )
        }
        let records = MapFrame.partition(labels.map { LabelAnchor(labelId: Int($0.label_id), tier: $0.tier, flags: $0.flags, x: CGFloat($0.x_pt), y: CGFloat($0.y_pt)) })
        self.init(
            pacing: Pacing(rawValue: out.pacing) ?? .full,
            activeFloor: Int(out.active_floor),
            viewMode: out.view_mode,
            surfaceStatus: SurfaceStatus(rawValue: out.surface_status) ?? .skipped,
            packageGeneration: out.package_generation,
            position: position,
            labels: records.labels,
            markers: records.markers,
            loadStage: out.load_stage,
            activeFloor3D: out.active_floor_3d != 0,
            readyFloorsCount: Int(out.ready_floors_count),
            totalFloorsCount: Int(out.total_floors_count),
            floors3dMask: out.floors_3d_mask,
            floorsPlanMask: out.floors_plan_mask,
            loadI: out.load_i,
            pipFlags: out.pip_flags,
            pipTransitionIndex: out.pip_transition_index
        )
    }
}
