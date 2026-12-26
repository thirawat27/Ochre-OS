# smoltcp for Ochre

This is the crate `smoltcp` 0.14.0 from crates.io (0BSD), the TCP/IP of the kernel, without its
examples, benches and integration tests. Two things differ. After it has asked for the hardware
address of a neighbour, it asks for the same one again only a second later, but for others at once.
The crate has one such pause for all, so an address that never answers (a name server that is not
there) kept every other neighbour from being found. That is `silent_until` in
`src/iface/neighbor.rs`, with the test `test_hush_is_for_one_address`.

When the interface gets another address, it forgets the neighbours, and now those pauses too.
Before, everything that this machine sent to itself or to a neighbour that it had just found stood
still for up to a second when DHCP answered. That is `flush` in the same file, with the test
`test_flush_ends_the_hush`.

To move to a newer version, copy the crate here and make the same changes again, unless they are
there.
