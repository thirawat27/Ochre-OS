#!/bin/sh
# Builds what the machine with the drivers of Linux starts from (docs/DRIVERS.md): its kernel, which
# is Linux as it is, and the files beside it. `ochre build` puts both into the system if they are
# there. Needs: curl, make, gcc, flex, bison, bc, the headers of libelf, and Rust with the
# target x86_64-unknown-linux-musl.
#
#   guest/build.sh [where the source is kept and built; build/guest by default]
set -eu

# The source as it was published, from an address that stays for years.
VERSION=7.0
SOURCE=http://archive.ubuntu.com/ubuntu/pool/main/l/linux/linux_7.0.0.orig.tar.gz
SHA256=c6343795c8c7e4feff55f5b309365c8e0eaf49cd6abcb412e32315313f149536

here=$(cd "$(dirname "$0")" && pwd)
out=$here/../build/guest
work=${1:-$out/work}
mkdir -p "$work" "$out"
work=$(cd "$work" && pwd)
source=$work/linux-$VERSION
objects=$work/objects-$VERSION

if [ ! -e "$source/.whole" ]; then
    curl -fL --retry 4 -o "$work/linux.tar.gz" "$SOURCE"
    echo "$SHA256  $work/linux.tar.gz" | sha256sum -c -
    rm -rf "$source"
    mkdir -p "$source"
    tar -xzf "$work/linux.tar.gz" -C "$source" --strip-components=1
    rm "$work/linux.tar.gz"
    touch "$source/.whole"
fi

mkdir -p "$objects"
rm -f "$objects/.config"
make -s -C "$source" O="$objects" ARCH=x86_64 tinyconfig
(cd "$source" && ./scripts/kconfig/merge_config.sh -m -O "$objects" "$objects/.config" "$here/linux/config" >/dev/null 2>&1)
make -s -C "$source" O="$objects" ARCH=x86_64 olddefconfig
# A new version may call something else: then nothing is to be missing silently.
missing=$(grep '=y$' "$here/linux/config" | while read -r line; do grep -qx "$line" "$objects/.config" || echo "$line"; done)
if [ -n "$missing" ]; then
    echo "this kernel does not have: $missing" >&2
    exit 1
fi
# The same files whoever builds them, and when.
export KBUILD_BUILD_TIMESTAMP='2026-01-01' KBUILD_BUILD_USER=ochre KBUILD_BUILD_HOST=ochre
make -s -C "$source" O="$objects" ARCH=x86_64 -j"${JOBS:-$(nproc)}" bzImage

(cd "$here/init" && CARGO_TARGET_DIR="$work/init" cargo build --quiet --release --locked --target x86_64-unknown-linux-musl)
cat >"$work/files" <<END
dir /dev 0755 0 0
nod /dev/null 0666 0 0 c 1 3
dir /proc 0755 0 0
dir /sys 0755 0 0
file /init $work/init/x86_64-unknown-linux-musl/release/driver-init 0755 0 0
END
"$objects/usr/gen_init_cpio" -t 1767225600 "$work/files" | gzip -9n >"$out/linux.files"
cp "$objects/arch/x86/boot/bzImage" "$out/linux"
cp "$source/COPYING" "$out/linux.licence"
ls -l "$out/linux" "$out/linux.files"
