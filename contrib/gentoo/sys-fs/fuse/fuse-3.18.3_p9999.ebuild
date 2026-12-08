# Copyright 1999-2026 Gentoo Authors
# Distributed under the terms of the GNU General Public License v2
# 20261205 - Created by Claude (claude.ai, Anthropic) - scottfk
# 20261208 - Pin by masking sys-fs/fuse:3::gentoo instead of a version - Claude - scottfk

# sys-fs/fuse 3.18.3 with its two helpers, fusermount3 (setuid root with
# USE=suid) and mount.fuse3, replaced by fuse-rs's (a strict-compatibility Rust
# port, built live from git).  libfuse3 itself, its headers, pkg-config file and
# man pages are sys-fs/fuse-3.18.3, built and installed as that ebuild does it;
# the Rust mount.fuse3 links it, as C's does.  The known differences from C are
# in /usr/share/doc/${PF}/fuse-rs/{QUIRKS,SECURITY}.md.  Keep Gentoo's
# builds out with a package.mask of sys-fs/fuse:3::gentoo (slot 3 only, so
# fuse 2 stays installable).  To go back to C, remove that mask, then
# emerge -1 =sys-fs/fuse-3.18.3, or from a binary package made with
# quickpkg: emerge -1K --getbinpkg=n =sys-fs/fuse-3.18.3 (a quickpkg is
# unsigned: with FEATURES=binpkg-request-signature, add
# FEATURES=-binpkg-request-signature for this emerge).

EAPI=8

MY_P="fuse-3.18.3"
# fuse-rs's Cargo.lock: update together.
CRATES="libc@0.2.191"
RUST_MIN_VER="1.88.0"

inherit cargo flag-o-matic git-r3 meson-multilib toolchain-funcs udev

DESCRIPTION="An interface for filesystems implemented in userspace (fuse-rs helpers)"
HOMEPAGE="https://github.com/scottfk/fuse-rs https://github.com/libfuse/libfuse"

EGIT_REPO_URI="https://github.com/scottfk/fuse-rs.git"
SRC_URI="
	https://github.com/libfuse/libfuse/releases/download/${MY_P}/${MY_P}.tar.gz
	${CARGO_CRATE_URIS}
"
S="${WORKDIR}/${MY_P}"
# The fuse-rs checkout.
RS="${WORKDIR}/fuse-rs"
EGIT_CHECKOUT_DIR="${RS}"

LICENSE="GPL-2 LGPL-2.1"
# Dependent crate licenses.
LICENSE+=" || ( Apache-2.0 MIT )"
SLOT="3/4"
IUSE="io-uring +suid systemtap"
# libfuse's tests run C's fusermount3 from its build directory; fuse-rs's
# differential tests need the C build, user namespaces and strace.
RESTRICT="test"

DEPEND="
	io-uring? (
		sys-libs/liburing:=[${MULTILIB_USEDEP}]
		sys-process/numactl
	)
"
RDEPEND="
	${DEPEND}
	>=sys-fs/fuse-common-3.3.0-r1
"
BDEPEND="
	virtual/pkgconfig
"

DOCS=( AUTHORS ChangeLog.rst README.md doc/README.NFS doc/kernel.txt )

pkg_setup() {
	# This replaces cargo.eclass's pkg_setup.
	rust_pkg_setup
}

src_unpack() {
	cargo_src_unpack
	git-r3_src_unpack
}

src_configure() {
	meson-multilib_src_configure

	pushd "${RS}" >/dev/null || die
	cargo_src_configure
	popd >/dev/null || die
}

multilib_src_configure() {
	# bug #853058
	tc-is-clang && filter-lto

	local emesonargs=(
		-Dexamples=false
		-Dtests=false
		$(meson_use systemtap enable-usdt)
		$(meson_use io-uring enable-io-uring)
		-Duseroot=false
		-Dinitscriptdir=
		-Dudevrulesdir="${EPREFIX}$(get_udevdir)/rules.d"
	)
	meson_src_configure
}

multilib_src_compile() {
	meson_src_compile

	if multilib_is_native_abi; then
		# mount.fuse3 links the libfuse3 just built, not the installed one.
		local -x RUSTFLAGS="${RUSTFLAGS} -L native=${BUILD_DIR}/lib"
		pushd "${RS}" >/dev/null || die
		cargo_src_compile -p fuse --bin fusermount3 --bin mount_fuse3
		popd >/dev/null || die
	fi
}

multilib_src_install_all() {
	# Installed via fuse-common
	rm -r "${ED}"{/etc,$(get_udevdir)} || die

	# fuse-rs's programs over C's.
	[[ -e ${ED}/usr/bin/fusermount3 ]] || die "no C fusermount3 to replace"
	[[ -e ${ED}/usr/sbin/mount.fuse3 ]] || die "no C mount.fuse3 to replace"
	rm "${ED}"/usr/bin/fusermount3 "${ED}"/usr/sbin/mount.fuse3 || die
	exeinto /usr/bin
	doexe "${RS}/$(cargo_target_dir)/fusermount3"
	exeinto /usr/sbin
	newexe "${RS}/$(cargo_target_dir)/mount_fuse3" mount.fuse3

	# useroot=false prevents the build system from doing this.
	use suid && fperms u+s /usr/bin/fusermount3

	# manually install man pages to respect compression
	rm -r "${ED}"/usr/share/man || die
	doman doc/{fusermount3.1,mount.fuse3.8}

	docinto fuse-rs
	dodoc "${RS}"/{README,QUIRKS,SECURITY}.md
}

pkg_postinst() {
	elog "fusermount3 and mount.fuse3 are now fuse-rs's. Their known differences"
	elog "from C are in ${EROOT}/usr/share/doc/${PF}/fuse-rs/{QUIRKS,SECURITY}.md*."
	elog "To go back, remove any package.mask of sys-fs/fuse:3::gentoo and"
	elog "emerge the C release: emerge -1 =sys-fs/fuse-3.18.3"
	elog "(or emerge -1K --getbinpkg=n =sys-fs/fuse-3.18.3 from a quickpkg,"
	elog "with FEATURES=-binpkg-request-signature if binary packages must be signed)."
}
