/*
 * knz_jni.c — JNI glue between dev.kanizu.nav.core.KnzNative and the C ABI
 * of knz-ffi (include/knz_ffi.h, built with feature `render`).
 *
 * It holds no logic of its own. It turns Java arrays into (pointer, length)
 * pairs, KnzBuffers into byte[] (UTF-8 JSON, decoded on the Kotlin side so
 * that supplementary characters survive), and a KNZ_ERROR / KNZ_PANIC into a
 * thrown KnzException. The one thing it owns is the ANativeWindow reference
 * behind an attached map surface: acquired at attach, released only after
 * knz_map_detach_surface has returned (the ABI's rule for Android).
 *
 * Handles are passed to Java as jlong. A map handle is a HostMap*, not the
 * KnzMap* itself, so that the window travels with it.
 */
#include <jni.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <android/native_window.h>
#include <android/native_window_jni.h>

#define KNZ_FFI_RENDER
#include "knz_ffi.h"

typedef struct HostMap {
  KnzMap *map;
  ANativeWindow *window; /* held while attached; touched on the UI thread only */
} HostMap;

static jclass g_exception_class;      /* dev.kanizu.nav.core.KnzException */
static jmethodID g_exception_ctor;    /* (I[B)V: status, error JSON */

JNIEXPORT jint JNI_OnLoad(JavaVM *vm, void *reserved) {
  (void)reserved;
  JNIEnv *env;
  if ((*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6) != JNI_OK) return JNI_ERR;
  jclass local = (*env)->FindClass(env, "dev/kanizu/nav/core/KnzException");
  if (local == NULL) return JNI_ERR;
  g_exception_class = (*env)->NewGlobalRef(env, local);
  (*env)->DeleteLocalRef(env, local);
  g_exception_ctor = (*env)->GetMethodID(env, g_exception_class, "<init>", "(I[B)V");
  if (g_exception_ctor == NULL) return JNI_ERR;
  return JNI_VERSION_1_6;
}

/* A new byte[] holding the buffer's bytes; the buffer is freed either way. */
static jbyteArray take_buffer(JNIEnv *env, KnzBuffer buffer) {
  jbyteArray array = (*env)->NewByteArray(env, (jsize)buffer.len);
  if (array != NULL && buffer.len > 0) {
    (*env)->SetByteArrayRegion(env, array, 0, (jsize)buffer.len, (const jbyte *)buffer.ptr);
  }
  knz_buffer_free(buffer);
  return array;
}

static void throw_status(JNIEnv *env, KnzStatus status, KnzBuffer error) {
  jbyteArray json = take_buffer(env, error);
  if (json == NULL) return; /* OutOfMemoryError pending */
  jthrowable exception = (jthrowable)(*env)->NewObject(env, g_exception_class, g_exception_ctor, (jint)status, json);
  if (exception != NULL) (*env)->Throw(env, exception);
}

static void throw_message(JNIEnv *env, const char *code, const char *message) {
  char json[256];
  snprintf(json, sizeof json, "{\"code\":\"%s\",\"message\":\"%s\"}", code, message);
  jbyteArray bytes = (*env)->NewByteArray(env, (jsize)strlen(json));
  if (bytes == NULL) return;
  (*env)->SetByteArrayRegion(env, bytes, 0, (jsize)strlen(json), (const jbyte *)json);
  jthrowable exception = (jthrowable)(*env)->NewObject(env, g_exception_class, g_exception_ctor, (jint)KNZ_ERROR, bytes);
  if (exception != NULL) (*env)->Throw(env, exception);
}

/* The result JSON on KNZ_OK; otherwise throws and returns NULL. */
static jbyteArray result(JNIEnv *env, KnzStatus status, KnzBuffer out) {
  if (status == KNZ_OK) return take_buffer(env, out);
  throw_status(env, status, out);
  return NULL;
}

/* A byte[] as a NUL-terminated C string (for methods and paths). Free with free(). */
static char *c_string(JNIEnv *env, jbyteArray bytes) {
  if (bytes == NULL) return NULL;
  jsize len = (*env)->GetArrayLength(env, bytes);
  char *s = malloc((size_t)len + 1);
  if (s == NULL) return NULL;
  (*env)->GetByteArrayRegion(env, bytes, 0, len, (jbyte *)s);
  s[len] = '\0';
  return s;
}

#define FN(name) Java_dev_kanizu_nav_core_KnzNative_##name

JNIEXPORT jint JNICALL FN(abiVersion)(JNIEnv *env, jclass cls) {
  (void)env, (void)cls;
  return (jint)knz_abi_version();
}

/* ── Packages ─────────────────────────────────────────────────────────── */

JNIEXPORT jlong JNICALL FN(packageOpen)(JNIEnv *env, jclass cls, jbyteArray path, jint verify) {
  (void)cls;
  char *c_path = c_string(env, path);
  if (c_path == NULL) {
    throw_message(env, "invalid_argument", "path");
    return 0;
  }
  KnzPackage *package = NULL;
  KnzBuffer out = {0};
  KnzStatus status = knz_package_open(c_path, (uint32_t)verify, &package, &out);
  free(c_path);
  if (status != KNZ_OK) {
    throw_status(env, status, out);
    return 0;
  }
  knz_buffer_free(out); /* the info JSON: fetched again with packageDescribe when wanted */
  return (jlong)(intptr_t)package;
}

JNIEXPORT void JNICALL FN(packageFree)(JNIEnv *env, jclass cls, jlong package) {
  (void)env, (void)cls;
  knz_package_free((KnzPackage *)(intptr_t)package);
}

JNIEXPORT jbyteArray JNICALL FN(packageDescribe)(JNIEnv *env, jclass cls, jlong package, jbyteArray what) {
  (void)cls;
  char *c_what = c_string(env, what);
  KnzBuffer out = {0};
  KnzStatus status = knz_package_describe((const KnzPackage *)(intptr_t)package, c_what, &out);
  free(c_what);
  return result(env, status, out);
}

/* ── Sessions ─────────────────────────────────────────────────────────── */

JNIEXPORT jlong JNICALL FN(sessionNew)(JNIEnv *env, jclass cls, jlong package) {
  (void)env, (void)cls;
  return (jlong)(intptr_t)knz_session_new((const KnzPackage *)(intptr_t)package);
}

JNIEXPORT void JNICALL FN(sessionFree)(JNIEnv *env, jclass cls, jlong session) {
  (void)env, (void)cls;
  knz_session_free((KnzSession *)(intptr_t)session);
}

JNIEXPORT jbyteArray JNICALL FN(sessionCall)(JNIEnv *env, jclass cls, jlong session, jbyteArray method, jbyteArray payload) {
  (void)cls;
  char *c_method = c_string(env, method);
  jsize len = payload == NULL ? 0 : (*env)->GetArrayLength(env, payload);
  jbyte *bytes = payload == NULL ? NULL : (*env)->GetByteArrayElements(env, payload, NULL);
  if (bytes == NULL && len > 0) { /* OutOfMemoryError is pending: make no further JNI calls. */
    free(c_method);
    return NULL;
  }
  KnzBuffer out = {0};
  KnzStatus status = knz_session_call((const KnzSession *)(intptr_t)session, c_method, (const uint8_t *)bytes, (size_t)len, &out);
  if (bytes != NULL) (*env)->ReleaseByteArrayElements(env, payload, bytes, JNI_ABORT);
  free(c_method);
  return result(env, status, out);
}

/* ── Maps ─────────────────────────────────────────────────────────────── */

static KnzViewport viewport(jint width_px, jint height_px, jfloat scale, jfloat top, jfloat right, jfloat bottom, jfloat left) {
  KnzViewport v = {
      .struct_size = sizeof(KnzViewport),
      .width_px = width_px > 0 ? (uint32_t)width_px : 0,
      .height_px = height_px > 0 ? (uint32_t)height_px : 0,
      .scale_factor = scale,
      .pad_top_pt = top,
      .pad_right_pt = right,
      .pad_bottom_pt = bottom,
      .pad_left_pt = left,
  };
  return v;
}

JNIEXPORT jlong JNICALL FN(mapNew)(JNIEnv *env, jclass cls, jlong package, jlong session) {
  (void)cls;
  HostMap *host = calloc(1, sizeof *host);
  if (host == NULL) {
    throw_message(env, "out_of_memory", "map");
    return 0;
  }
  KnzBuffer out = {0};
  KnzStatus status = knz_map_new((const KnzPackage *)(intptr_t)package, (const KnzSession *)(intptr_t)session, &host->map, &out);
  if (status != KNZ_OK) {
    free(host);
    throw_status(env, status, out);
    return 0;
  }
  knz_buffer_free(out);
  return (jlong)(intptr_t)host;
}

/* Detaches, then lets go of the window: never the other way round. */
static void detach(HostMap *host) {
  knz_map_detach_surface(host->map);
  if (host->window != NULL) {
    ANativeWindow_release(host->window);
    host->window = NULL;
  }
}

JNIEXPORT void JNICALL FN(mapFree)(JNIEnv *env, jclass cls, jlong handle) {
  (void)env, (void)cls;
  HostMap *host = (HostMap *)(intptr_t)handle;
  if (host == NULL) return;
  detach(host);
  knz_map_free(host->map);
  free(host);
}

JNIEXPORT jbyteArray JNICALL FN(mapAttach)(JNIEnv *env, jclass cls, jlong handle, jobject surface, jint width_px, jint height_px, jfloat scale,
                                           jfloat top, jfloat right, jfloat bottom, jfloat left) {
  (void)cls;
  HostMap *host = (HostMap *)(intptr_t)handle;
  /* Whatever happens next, the surface attached before is gone (the ABI detaches it too). */
  detach(host);
  ANativeWindow *window = ANativeWindow_fromSurface(env, surface);
  if (window == NULL) {
    throw_message(env, "surface_unusable", "ANativeWindow_fromSurface returned null");
    return NULL;
  }
  KnzViewport v = viewport(width_px, height_px, scale, top, right, bottom, left);
  KnzBuffer out = {0};
  KnzStatus status = knz_map_attach_android_window(host->map, window, &v, &out);
  if (status != KNZ_OK) {
    /* The map holds no surface after a failed attach: the window can go at once. */
    ANativeWindow_release(window);
    throw_status(env, status, out);
    return NULL;
  }
  host->window = window;
  return take_buffer(env, out);
}

JNIEXPORT void JNICALL FN(mapDetach)(JNIEnv *env, jclass cls, jlong handle) {
  (void)env, (void)cls;
  detach((HostMap *)(intptr_t)handle);
}

JNIEXPORT void JNICALL FN(mapSetViewport)(JNIEnv *env, jclass cls, jlong handle, jint width_px, jint height_px, jfloat scale, jfloat top,
                                          jfloat right, jfloat bottom, jfloat left) {
  (void)cls;
  HostMap *host = (HostMap *)(intptr_t)handle;
  KnzViewport v = viewport(width_px, height_px, scale, top, right, bottom, left);
  KnzBuffer out = {0};
  KnzStatus status = knz_map_set_viewport(host->map, &v, &out);
  if (status != KNZ_OK) throw_status(env, status, out);
}

JNIEXPORT void JNICALL FN(mapSetSuspended)(JNIEnv *env, jclass cls, jlong handle, jboolean suspended) {
  (void)env, (void)cls;
  knz_map_set_suspended(((HostMap *)(intptr_t)handle)->map, suspended ? 1 : 0);
}

JNIEXPORT void JNICALL FN(mapGesture)(JNIEnv *env, jclass cls, jlong handle, jfloat cx, jfloat cy, jfloat dx, jfloat dy, jfloat zoom,
                                      jfloat d_azimuth, jfloat d_tilt) {
  (void)env, (void)cls;
  knz_map_gesture(((HostMap *)(intptr_t)handle)->map, cx, cy, dx, dy, zoom, d_azimuth, d_tilt);
}

/*
 * `buffer` is a direct ByteBuffer laid out as one KnzFrameOut (88 bytes)
 * followed by `labels_max` KnzLabelAnchor records (20 bytes each), in native
 * (little-endian) byte order. Nothing is allocated on the way: the frame loop
 * stays allocation-free on both sides.
 */
JNIEXPORT void JNICALL FN(mapRenderFrame)(JNIEnv *env, jclass cls, jlong handle, jfloat dt_s, jobject buffer, jint labels_max) {
  (void)cls;
  HostMap *host = (HostMap *)(intptr_t)handle;
  uint8_t *base = (*env)->GetDirectBufferAddress(env, buffer);
  jlong capacity = (*env)->GetDirectBufferCapacity(env, buffer);
  if (base == NULL || labels_max < 0 ||
      capacity < (jlong)sizeof(KnzFrameOut) + (jlong)labels_max * (jlong)sizeof(KnzLabelAnchor)) {
    throw_message(env, "invalid_argument", "frame buffer too small or not direct");
    return;
  }
  KnzFrameOut *frame = (KnzFrameOut *)base;
  frame->struct_size = sizeof(KnzFrameOut);
  KnzLabelAnchor *labels = labels_max > 0 ? (KnzLabelAnchor *)(base + sizeof(KnzFrameOut)) : NULL;
  KnzBuffer err = {0};
  KnzStatus status = knz_map_render_frame(host->map, dt_s, labels, (size_t)labels_max, frame, &err);
  if (status != KNZ_OK) throw_status(env, status, err);
}

JNIEXPORT jbyteArray JNICALL FN(mapCall)(JNIEnv *env, jclass cls, jlong handle, jbyteArray method, jbyteArray payload) {
  (void)cls;
  HostMap *host = (HostMap *)(intptr_t)handle;
  char *c_method = c_string(env, method);
  jsize len = payload == NULL ? 0 : (*env)->GetArrayLength(env, payload);
  jbyte *bytes = payload == NULL ? NULL : (*env)->GetByteArrayElements(env, payload, NULL);
  if (bytes == NULL && len > 0) { /* OutOfMemoryError is pending: make no further JNI calls. */
    free(c_method);
    return NULL;
  }
  KnzBuffer out = {0};
  KnzStatus status = knz_map_call(host->map, c_method, (const uint8_t *)bytes, (size_t)len, &out);
  if (bytes != NULL) (*env)->ReleaseByteArrayElements(env, payload, bytes, JNI_ABORT);
  free(c_method);
  return result(env, status, out);
}
