// Lets the trainer read and change the memory of a game of which nothing is
// known. Searching, locks and everything else happen in the trainer, so that
// they can improve without patching the game again.
#pragma once

namespace memory {

/// Starts the network thread.
void start();

}
