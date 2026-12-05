package dev.kanizu.nav.core

import android.view.Surface
import java.nio.ByteBuffer

/**
 * The C ABI of knz-ffi (`include/knz_ffi.h`, feature `render`) as JNI entry
 * points; implemented by `src/main/c/knz_jni.c`. Strings travel as UTF-8
 * byte arrays both ways. Every function that can fail throws [KnzException].
 *
 * Use the typed wrappers in this package ([KnzPackage], [KnzSession], [KnzMap])
 * rather than these.
 */
internal object KnzNative {
    init {
        System.loadLibrary("knz_ffi")
        System.loadLibrary("knz_jni")
    }

    @JvmStatic external fun abiVersion(): Int

    @JvmStatic external fun packageOpen(path: ByteArray, verify: Int): Long
    @JvmStatic external fun packageFree(pkg: Long)
    @JvmStatic external fun packageDescribe(pkg: Long, what: ByteArray): ByteArray

    @JvmStatic external fun sessionNew(pkg: Long): Long
    @JvmStatic external fun sessionFree(session: Long)
    @JvmStatic external fun sessionCall(session: Long, method: ByteArray, payload: ByteArray): ByteArray

    @JvmStatic external fun mapNew(pkg: Long, session: Long): Long
    @JvmStatic external fun mapFree(map: Long)
    @JvmStatic external fun mapAttach(
        map: Long, surface: Surface, widthPx: Int, heightPx: Int, scale: Float,
        padTop: Float, padRight: Float, padBottom: Float, padLeft: Float,
    ): ByteArray
    @JvmStatic external fun mapDetach(map: Long)
    @JvmStatic external fun mapSetViewport(
        map: Long, widthPx: Int, heightPx: Int, scale: Float,
        padTop: Float, padRight: Float, padBottom: Float, padLeft: Float,
    )
    @JvmStatic external fun mapSetSuspended(map: Long, suspended: Boolean)
    @JvmStatic external fun mapGesture(
        map: Long, cxPt: Float, cyPt: Float, panDxPt: Float, panDyPt: Float, zoom: Float, dAzimuthRad: Float, dTiltRad: Float,
    )
    @JvmStatic external fun mapRenderFrame(map: Long, dtS: Float, buffer: ByteBuffer, labelsMax: Int)
    @JvmStatic external fun mapCall(map: Long, method: ByteArray, payload: ByteArray): ByteArray
}
