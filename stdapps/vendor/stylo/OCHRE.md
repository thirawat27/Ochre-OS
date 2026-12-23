# Stylo for Ochre

This is the crate `stylo` 0.26.0 from crates.io (MPL-2.0), the CSS engine of Firefox that Blitz uses.
One thing differs: in `global_style_data.rs` the four conditions
`all(target_arch = "wasm32", not(feature = "gecko"))` also hold for `target_os = "ochre"`. They choose
the handle of a thread, for which the crate knows only Unix, Windows and WebAssembly.

To move to a newer version, copy the crate here and make the same change again.
