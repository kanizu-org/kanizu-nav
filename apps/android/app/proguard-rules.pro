# JNI: knz_jni.c binds Java_dev_kanizu_nav_core_KnzNative_* by name and
# constructs KnzException(int, byte[]) by FindClass / GetMethodID.
-keep class dev.kanizu.nav.core.KnzNative { native <methods>; }
-keep class dev.kanizu.nav.core.KnzException { <init>(int, byte[]); }
