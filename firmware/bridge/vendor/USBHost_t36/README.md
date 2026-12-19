# USB host library (vendored)

A copy of the parts of USBHost_t36 the bridge box uses, under its MIT
licence (kept in each file; see also `NOTICE` at the root).

Our changes are marked `Fades bridge:` in `ehci.cpp`: weak hooks that let
the box's own isochronous engine (`teensy/tunnel_teensy/iso.cpp`) use the
periodic schedule — the frame list's address, each change of a slot's head,
and the periodic interrupt. Every write to the periodic table goes through
one function, so the engine sees it.
