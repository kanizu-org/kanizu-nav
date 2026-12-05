package dev.kanizu.nav.core

import android.view.Surface
import java.io.File
import java.nio.ByteBuffer

/** Anything that answers knz JSON calls: a session, a map, or a fake in tests. */
fun interface JsonCaller {
    /** `payload` is a JSON document, or empty for methods that take none. Returns the result JSON. */
    fun call(method: String, payload: String): String
}

/** How much of an archive [KnzPackage.open] hashes. */
enum class Verify(internal val raw: Int) { Full(0), Index(1), None(2) }

/**
 * An open `.knznav` package (`KnzPackage`). Immutable and usable from any
 * thread; memory-maps the file, which must stay unmodified while open.
 */
class KnzPackage private constructor(handle: Long) : AutoCloseable {
    @Volatile internal var handle: Long = handle
        private set

    fun describe(what: String): String = KnzNative.packageDescribe(live(), what.encodeToByteArray()).decodeToString()

    override fun close() {
        val h = handle
        handle = 0
        if (h != 0L) KnzNative.packageFree(h)
    }

    internal fun live(): Long = handle.also { check(it != 0L) { "package is closed" } }

    companion object {
        val abiVersion: Int get() = KnzNative.abiVersion()

        fun open(file: File, verify: Verify = Verify.Full): KnzPackage =
            KnzPackage(KnzNative.packageOpen(file.absolutePath.encodeToByteArray(), verify.raw))
    }
}

/** A routing / guidance / positioning session (`KnzSession`). Serialises its own calls. */
class KnzSession(pkg: KnzPackage) : AutoCloseable, JsonCaller {
    @Volatile internal var handle: Long = KnzNative.sessionNew(pkg.live())
        private set

    override fun call(method: String, payload: String): String =
        KnzNative.sessionCall(live(), method.encodeToByteArray(), payload.encodeToByteArray()).decodeToString()

    override fun close() {
        val h = handle
        handle = 0
        if (h != 0L) KnzNative.sessionFree(h)
    }

    private fun live(): Long = handle.also { check(it != 0L) { "session is closed" } }
}

/**
 * The map view (`KnzMap`) of one package, mirroring one session's route and
 * position. Its own calls are serialised by the library; the owner
 * ([dev.kanizu.nav.map.MapHost]) guarantees that [close] happens after the
 * last frame and on the thread that attaches and detaches surfaces.
 */
class KnzMap(pkg: KnzPackage, session: KnzSession?) : AutoCloseable, JsonCaller {
    @Volatile private var handle: Long = KnzNative.mapNew(pkg.live(), session?.handle ?: 0L)

    val isClosed: Boolean get() = handle == 0L

    /** Attaches [surface] (its ANativeWindow is held until [detach]); returns the map's description JSON. */
    fun attach(surface: Surface, viewport: Viewport): String = with(viewport) {
        KnzNative.mapAttach(live(), surface, widthPx, heightPx, scale, padTop, padRight, padBottom, padLeft).decodeToString()
    }

    /** Returns once the GPU is idle and the window released: call before surfaceDestroyed returns. */
    fun detach() = KnzNative.mapDetach(live())

    fun setViewport(viewport: Viewport) = with(viewport) {
        KnzNative.mapSetViewport(live(), widthPx, heightPx, scale, padTop, padRight, padBottom, padLeft)
    }

    /** `true` returns once the GPU is idle: call from onPause before it returns. */
    fun setSuspended(suspended: Boolean) = KnzNative.mapSetSuspended(live(), suspended)

    fun gesture(cxPt: Float, cyPt: Float, panDxPt: Float, panDyPt: Float, zoom: Float, dAzimuthRad: Float, dTiltRad: Float) =
        KnzNative.mapGesture(live(), cxPt, cyPt, panDxPt, panDyPt, zoom, dAzimuthRad, dTiltRad)

    /** Draws one frame; the result is written into [out]'s buffer. */
    fun renderFrame(dtS: Float, out: FrameBuffer) = KnzNative.mapRenderFrame(live(), dtS, out.buffer, out.labelsMax)

    override fun call(method: String, payload: String): String =
        KnzNative.mapCall(live(), method.encodeToByteArray(), payload.encodeToByteArray()).decodeToString()

    override fun close() {
        val h = handle
        handle = 0
        if (h != 0L) KnzNative.mapFree(h)
    }

    private fun live(): Long = handle.also { check(it != 0L) { "map is closed" } }
}

/** `KnzViewport`: physical pixels, density, and the points other UI covers at each edge. */
data class Viewport(
    val widthPx: Int,
    val heightPx: Int,
    val scale: Float,
    val padTop: Float = 0f,
    val padRight: Float = 0f,
    val padBottom: Float = 0f,
    val padLeft: Float = 0f,
)

/** A reusable direct buffer for [KnzMap.renderFrame]: one `KnzFrameOut` then `labelsMax` `KnzLabelAnchor`s. */
class FrameBuffer(val labelsMax: Int) {
    val buffer: ByteBuffer = ByteBuffer.allocateDirect(MapFrame.FRAME_BYTES + labelsMax * MapFrame.LABEL_BYTES)
        .order(java.nio.ByteOrder.nativeOrder())
}
