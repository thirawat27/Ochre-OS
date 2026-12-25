# smoltcp for Ochre

This is the crate `smoltcp` 0.14.0 from crates.io (0BSD), the TCP/IP of the kernel, without its
examples, benches and integration tests. One thing differs: after it has asked for the hardware
address of a neighbour, it asks for the same one again only a second later, but for others at once.
The crate has one such pause for all, so an address that never answers (a name server that is not
there) kept every other neighbour from being found. That is `silent_until` in
`src/iface/neighbor.rs`, with the test `test_hush_is_for_one_address`.

To move to a newer version, copy the crate here and make the same change again, unless it is there.
