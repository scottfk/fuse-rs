#!/bin/bash
# build-reference.sh - build upstream C fusermount3 and mount.fuse3 at the pinned release, for the differential tests
#
# 20261204 - Created by Claude (claude.ai, Anthropic) - scottfk
#
# Usage: tools/build-reference.sh [DIR]
#
# DIR defaults to ../fuse (next to this checkout), which is where the tests will
# look (override with FUSE_REFERENCE=/path/to/fuse). The sources are the
# fuse-3.18.3 release tarball; sys-fs/fuse-3.18.3 applies no source patches. The
# meson options are the ebuild's for hydra's USE="io-uring suid -systemtap
# -test", with meson.eclass's defaults (buildtype plain, so assertions stay on),
# plus the examples, which the tests mount (they don't change fusermount3 or
# mount.fuse3). The build is in DIR/build.

set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
dir=${1:-$here/../fuse}
rel=$(cat "$here/tools/REFERENCE_TAG")
distdir=${DISTDIR:-/var/cache/distfiles}
tarball=$distdir/$rel.tar.gz
url=https://github.com/libfuse/libfuse/releases/download/$rel/$rel.tar.gz

if [[ ! -f $dir/meson.build ]]; then
	if [[ ! -f $tarball ]]; then
		tarball=$(mktemp -d)/$rel.tar.gz
		curl -fsSL -o "$tarball" "$url"
	fi
	mkdir -p "$dir"
	tar -xzf "$tarball" -C "$dir" --strip-components=1
fi
cd "$dir"
if [[ ! -f build/build.ninja ]]; then
	CFLAGS="${CFLAGS:--O3 -pipe -march=native}" \
	LDFLAGS="${LDFLAGS:--Wl,-O1 -Wl,--as-needed -Wl,-z,pack-relative-relocs}" \
	meson setup build --buildtype plain -Db_ndebug=if-release -Db_pch=false -Dwerror=false \
		--prefix /usr --libdir lib64 --sysconfdir /etc --localstatedir /var/lib \
		-Dexamples=true -Dtests=false -Denable-usdt=false -Denable-io-uring=true \
		-Duseroot=false -Dinitscriptdir= -Dudevrulesdir=/lib/udev/rules.d >/dev/null
fi
ninja -C build >/dev/null
echo "reference: $dir/build (util/fusermount3 util/mount.fuse3 example/)"
