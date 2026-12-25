// Between the starter library, through which the game reads the time, and the
// bridge, which gets the speed from the trainer.
#pragma once
#ifdef __cplusplus
#include <atomic>
#define SHARED(type) std::atomic<type>
#else
#include <stdatomic.h>
#define SHARED(type) _Atomic(type)
#endif

struct Clock {
    /// The factor on the time that the engine sees.
    SHARED(float) speed;
    /// Whether the game has asked for the time in a frame, so that the speed
    /// makes a difference.
    SHARED(int) asked;
};

#ifndef __cplusplus
/// A function of the game's library, from forwarder.c.
void* original(const char* name);
/// Tells the bridge about the clock. The bridge can be null.
void loaded(void* bridge);
#endif
