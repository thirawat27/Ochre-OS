# Taffy for Ochre

This is the crate `taffy` 0.17.0 from crates.io (MIT), which Blitz uses to lay pages out, without its
examples. One thing differs: a flex or grid container whose width its parent gives gets its height
from its `aspect-ratio`, as a block does already, and more if what is in it needs more. That is
`src/compute/ratio.rs`, called at the start of `compute_flexbox_layout` and `compute_grid_layout`.

To move to a newer version, copy the crate here and make the same change again, unless it is there.
