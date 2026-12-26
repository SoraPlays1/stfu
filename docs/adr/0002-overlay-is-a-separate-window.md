# The Overlay is a separate window, never part of the game

The Warning has to show over games. We draw it in our own always-on-top, click-through window instead of hooking the game's graphics the way some overlays do, because hooking means loading code into another process, which anti-cheat software can punish.

## Consequences

A game in exclusive fullscreen can cover the Overlay. The Talker should use borderless or windowed fullscreen.
