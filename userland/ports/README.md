# Ports

Programs from elsewhere as apps for Ochre: one file (`.oapp`) each, for x86_64 and AArch64. They
are not part of the system image. What comes from the outside is used as it was published;
the windows, the fonts and the file access around it are written for Ochre.

| App | What it does | Made with |
|---|---|---|
| `player` | plays MP3, MP2, AAC, ALAC, FLAC, Opus, Vorbis, WAV, AIFF and tracker music (MOD, XM, S3M, IT), and the sound of MP4, WebM and Matroska files | Symphonia and opuscule (MPL-2.0), xmrs and xmrsplayer (MIT) |
| `svgview` | shows SVG drawings at any size and saves them as PNG | resvg and usvg (Apache-2.0 or MIT) |
| `life` | Conway's Game of Life; the example of a small program in C with a window | written for Ochre |
| `sqlite` | databases in a single file, with SQL from the Terminal | SQLite (public domain) |

The licences of everything in an app are in its `files/LICENSES.txt`.

Two limits of `player`: AAC with more than two channels is refused, and HE-AAC plays without its
high notes, which are described in a part of the file that Symphonia does not know.

## Build

In the folder of Ochre-OS:

```sh
ochre app userland/ports/player     # build/apps/player-….oapp
ochre preview userland/ports/player # a picture of its window, without booting
ochre put userland/ports/samples/test.mp3 /Music/
```

`life` and `sqlite` are C programs: they need clang and ld.lld ([docs/C.md](../../docs/C.md#building-a-c-program)).

## From the Terminal

```sh
player song.mp3 out.wav         # converts
svgview drawing.svg out.png 800 # 800 pixels wide
life --steps 1 ... '###' ...    # one step of a field
sqlite notes.db "select 1+1"    # or without SQL: a prompt; .help lists its commands
```

`sqlite` is a small shell of our own (`main.c`), not the official one. There are no record locks in
Ochre: while a program writes, a folder `notes.db.lock` keeps others out. After a crash it may
stay, and has to be removed by hand.
