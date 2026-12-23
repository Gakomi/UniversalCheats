// Takes the place of the first library that a game loads: Unity's small
// libmain.so, or libgame.so in newer games with GameActivity. The original lives
// on as libuniversalcheats_main.so. This library depends on it, so Android still
// finds its Java_* functions through this one.
#include <dlfcn.h>
#include <jni.h>

static void* original(const char* name) {
    // Asking our own handle would only find the functions below again.
    void* library = dlopen("libuniversalcheats_main.so", RTLD_NOW);
    return library ? dlsym(library, name) : 0;
}

JNIEXPORT jint JNICALL JNI_OnLoad(JavaVM* vm, void* reserved) {
    jint (*load)(JavaVM*, void*) = (jint (*)(JavaVM*, void*))original("JNI_OnLoad");
    const jint version = load ? load(vm, reserved) : JNI_VERSION_1_6;
    // The game works without it, so a failure is of no interest here.
    dlopen("libuniversalcheats_unity.so", RTLD_NOW);
    return version;
}

JNIEXPORT void JNICALL JNI_OnUnload(JavaVM* vm, void* reserved) {
    void (*unload)(JavaVM*, void*) = (void (*)(JavaVM*, void*))original("JNI_OnUnload");
    if (unload) unload(vm, reserved);
}
