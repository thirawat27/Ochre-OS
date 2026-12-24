# QBNex for Ochre

This is a part of [QBNex](https://github.com/thirawat27/QBNex) 2.7.0, commit
`3e8d6d8`: the runner `qb-exec` (`crates`), the compiler (`compiler`, which is written in BASIC, and
`bootstrap/qbnex.qir`, what it makes of itself) and the standard library (`compiler/stdlib`).
`userland/shell/basic` links the runner, and starts the compiler with it.

Licence: GPL-3.0-or-later with the QBNex Compiled Program Exception (`LICENSE`,
`LICENSE-EXCEPTION.txt`, `NOTICE.txt`; `licenses` has those of the parts that QBNex took from others).
The sources in `compiler` are here because they are the source of `bootstrap/qbnex.qir`. A program
only needs `compiler/stdlib` and `compiler/support` of them.

## Left out

The launcher and native kits, the editor tools, the debugger, the build for browsers, the installers,
the documentation, the examples and the conformance programs of QBNex, and
`crates/engine/link/src/toolchain.rs`.

## Changed

What an ordinary computer needs and Ochre does not have is behind features, which the crates here do
not declare: `desktop` (winit, softbuffer, arboard, crossterm, cpal, gilrs), `gpu` (glutin, 3D),
`net` (ureq, rustls, sockets) and `jit` (Cranelift, the linker). The dependencies are gone from the
manifests. With the features in QBNex itself, all of this could go back there.

| Where | What |
|---|---|
| `Cargo.toml`, `Cargo.lock`, all manifests | a workspace of its own for these crates, without the dependencies above |
| `runtime/core/src/embed.rs` | new: what the program around the runner supplies (window, clipboard, terminal, shell) |
| `runtime/core/src/window.rs`, `window/embedded.rs` | new loop for a window of that program |
| `runtime/core/src/gl_off.rs`, `gamepad.rs`, `screen.rs`, `clipboard.rs` | stand-ins without the features |
| `runtime/core/src/gfs/other.rs`, `fsops.rs`, `shell.rs`, `error.rs` | files, folders and `SHELL` on a system that is neither Unix nor Windows |
| `runtime/core/src/console/{stdio,keys,text}.rs` | the console without the C library: escape sequences for `LOCATE`, `COLOR` and `CLS`, keys from `embed.rs` |
| `runtime/audio/src/device.rs` | `set_output`: who plays the mix |
| `runtime/ext/src/http.rs` | `set_client`: who sends requests |
| `runtime/ext/src/{chat,hub,ws,ffi}.rs` | WebSockets and the download of models need `net`; so do their tests |
| `engine/exec/src/lib.rs`, `vm/library.rs` | `set_symbols`: functions for `DECLARE LIBRARY` from the program around the runner |
| `engine/exec/src/vm.rs`, `vm/errors.rs` | `Vm::error_places`: where an error came from, with the calls that led there |
| `engine/exec/src/rt/{builtins,dosx}.rs` | `_OS$` has `[OCHRE]`; `RUN` and `CHAIN` take a `.bas` file; `SHELL` through `embed.rs` |
| `engine/exec/src/main.rs`, `engine/jit`, `engine/link` | parts of the native build behind `jit` |
| `compiler/stdlib/sys.bas` | `Sys_Platform$` is `ochre` |

`_OS$` also keeps the mark that programs (and the compiler) take as "paths with `/`".

## Tests

`cargo test --workspace` in this folder, on the computer of a developer.

## A newer version

Take the difference between the first commit of this folder in Ochre's history, which has the files
as they were, and today. Copy the same files of the new version over the folder, apply the
difference, and compare `Cargo.lock`. Change the version and the commit above.
