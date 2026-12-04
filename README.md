# fuse-rs

A drop-in port/reimplementation, in Rust, of the setuid mount helper of
[libfuse](https://github.com/libfuse/libfuse) 3, `fusermount3`, and of its `mount.fuse3`
helper. Currently just something fun for me to tinker with in Claude, and the follow-on
to [shadow-rs](https://github.com/scottfk/shadow-rs) and the ports before it.

`fusermount3` is how an unprivileged user mounts and unmounts a FUSE file system: it is
installed setuid root, takes a mount point and mount options from the user, opens
`/dev/fuse`, mounts, and hands the descriptor back to the file system process over a
socket. Its checks are what stand between any local user and the kernel's `mount()`, and
it has had real CVEs (option injection through commas and newlines, races on the mount
point), so it is the part of libfuse where memory safety matters most.

## Goals

- **Drop-in compatible with fuse 3.18.3** (Gentoo's `sys-fs/fuse`), as built for hydra:
  the same options; the same handling of `/etc/fuse.conf` (`user_allow_other`,
  `mount_max`), of the mount point and of the options a user may pass; the same mounts,
  with the same `mount()` (or new mount API) calls and options; the same protocol with
  libfuse over `_FUSE_COMMFD`; the same `auto_unmount` monitor; the same messages and exit
  statuses. Upstream quirks are reproduced on purpose and listed in QUIRKS.md.
  Improvements come later, as deliberate changes.
- **libfuse itself stays C.** `libfuse3.so` runs inside each file system's own,
  unprivileged process; only the helpers are ported.
- **Linux only.**
- **Small and boring:** `libc` as the only outside crate dependency, no async, and
  `unsafe` confined to `sys` modules.

## Status

Just started (2026-12-04): this PR has the project docs and the reference build. The plan
and its status live in the [roadmap](#roadmap) below, which is updated as each step
lands.

The reference is the `fuse-3.18.3` release tarball (Gentoo applies no source patches to
it), built as `sys-fs/fuse-3.18.3` builds it
([tools/build-reference.sh](tools/build-reference.sh)): meson with USE="io-uring suid
-systemtap -test" (`-Denable-io-uring=true -Denable-usdt=false -Duseroot=false`),
buildtype `plain` as meson.eclass sets it (so assertions are on), plus the example file
systems, which the tests mount. The reference `fusermount3` and `mount.fuse3` import
exactly the same symbols as the installed ones.

## Layout

Upstream's code in scope is about 2,300 lines: `util/fusermount.c` with the parts of
`lib/mount_util.c`, `lib/util.c` and `lib/fuse_log.c` it's built with, and
`util/mount.fuse.c`. The plan is one crate with two binaries:

| Path | What |
|---|---|
| `crates/fuse/src/bin/fusermount3.rs` | `util/fusermount.c` |
| `crates/fuse/src/bin/mount_fuse3.rs` | `util/mount.fuse.c` |
| `crates/fuse/src/lib/` | `lib/mount_util.c`, `lib/util.c`, `lib/fuse_log.c`, and what the two programs share |
| `crates/fuse/src/sys.rs` | every call into C: mount and the new mount API, `setfsuid`, descriptor passing |
| `crates/fuse/tests/` | differential tests and the harness |
| `contrib/gentoo/` | packaging |
| `tools/` | the reference build |

## Testing

As in shadow-rs, each case runs the C build and then the port in a private user, mount
and pid namespace, with the programs installed setuid where the case says and run as
root or as other users. FUSE mounts work in a user namespace (Linux 4.18 and later), so
the cases make real mounts: the reference's example file systems (`hello`,
`passthrough`) mount through `fusermount3` as they would on a real system, and the
comparison covers stdout, stderr, the exit status, syslog, the mount table afterward,
`/etc/mtab` where it's a file, what the file system process got back over
`_FUSE_COMMFD`, and the system calls that touch the mount point (strace, for runs that
aren't setuid).

## Roadmap

1. **Groundwork and fusermount3:** the workspace and harness; `fusermount3`'s options,
   `/etc/fuse.conf`, the mount (opening `/dev/fuse`, the checks on the mount point and on
   the options, building the mount data, the old and new mount APIs), passing the
   descriptor back over `_FUSE_COMMFD`, and unmounting (`-u`, `-z`, `-q`).
2. **auto_unmount and mount.fuse3:** the monitor that unmounts when the file system
   process goes away, and `mount.fuse3` (the `type#source` forms, `setuid=`,
   `drop_privileges`, the options it passes on).
3. **Hostile input:** option injection (commas, newlines, `=` and unknown options), mount
   points that are symlinks, change under the program or sit in other users'
   directories, `mount_max`, file descriptors closed and limits low, hostile
   environments, and `/etc/mtab` as a file.
4. **Packaging:** a Gentoo ebuild that installs the two Rust helpers over C's and leaves
   libfuse as C builds it, a rehearsal on the test VM, then hydra.

Not planned: libfuse (`libfuse3.so`), CUSE, and fuse 2 (`sys-fs/fuse:0` and its
`fusermount`).

## License

GPL-2.0-only, as `fusermount` and `mount.fuse` (see [LICENSE](LICENSE), upstream's
`GPL2.txt`). The library files the port draws on (`lib/mount_util.c` and the others) are
LGPL-2.1, which allows this.
