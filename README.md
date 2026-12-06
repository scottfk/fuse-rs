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

Both programs are ported, tested against hostile input, and packaged for Gentoo
(2026-12-05). All four phases are done, and hydra has run both since 2026-12-06 (see
[How hydra uses it](#how-hydra-uses-it)).

- **`fusermount3` (phase 1):** mounting and unmounting as root and as a user,
  `/etc/fuse.conf`, every mount option, the checks on the mount point, descriptor
  passing over `_FUSE_COMMFD`, `auto_unmount` and `--auto-unmount`, and `/etc/mtab`
  and `/run/mount/utab` bookkeeping.
- **`mount.fuse3` (phase 2):** the `type#source` forms and `mount.fuse.<type>`
  names, the options it drops and adds, `setuid=`, and `drop_privileges` (mounting
  through libfuse's `fuse_open_channel()`, then dropping every capability and
  locking the securebits).
- **Hostile input (phase 3):** about 120 more cases of what a local user can throw at
  the setuid `fusermount3`, and at `mount.fuse3`. They cover options smuggled past the
  checks, mount points that aren't what they seem, other users' mounts, closed
  descriptors, low limits, ignored signals, umasks, environments and argument vectors.
  Nothing got past C's checks or the port's, and both behave the same throughout.
- **Packaging (phase 4):** `contrib/gentoo/sys-fs/fuse/fuse-3.18.3_p9999.ebuild`
  builds sys-fs/fuse-3.18.3 as Gentoo does (libfuse3, headers, man pages) and
  installs fuse-rs's `fusermount3` (setuid root with USE=suid) and `mount.fuse3` over
  C's. Rehearsed on the test VM: C 3.18.3, then fuse-rs, then back to C from a
  `quickpkg` binary package, with
  [tools/vm-fusecheck.sh](tools/vm-fusecheck.sh) (libfuse's `hello` mounted as a
  user, as root, through `mount.fuse3` with `setuid=` and `drop_privileges`,
  `auto_unmount`, `allow_other` with and without `user_allow_other`) giving the same
  output for both builds.

They match C in about 500 differential cases, system calls included, and real libfuse
file systems mount, serve and unmount through both.
The plan and its status live in the [roadmap](#roadmap) below, which is updated as each
step lands.

### How hydra uses it

Since 2026-12-06, hydra runs `sys-fs/fuse-3.18.3_p9999`: the Rust `fusermount3`
(setuid root) and `mount.fuse3` over C's libfuse, alongside hydra's other ports.
`/etc/fuse.conf` sets nothing, so `allow_other` stays root's. Every FUSE mount a user
makes goes through `fusermount3`: on hydra that is the desktop's document portal
(`xdg-document-portal`, at `/run/user/1000/doc`) at every login, and an rclone mount of
a Google Drive in the owner's home directory.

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
`util/mount.fuse.c`. One crate, with a binary per program:

| Path | What |
|---|---|
| `crates/fuse/src/bin/fusermount3.rs` | `util/fusermount.c` |
| `crates/fuse/src/bin/mount_fuse3.rs` | `util/mount.fuse.c`, installed as `mount.fuse3`; like C, it links `libfuse3.so.4` for `fuse_open_channel()` |
| `crates/fuse/src/mount_util.rs` | `lib/mount_util.c`: the `/bin/mount` and `/bin/umount` bookkeeping, resolving the mount point, `fuseblk` support |
| `crates/fuse/src/util.rs` | `lib/util.c`'s `libfuse_strtol()` |
| `crates/fuse/src/out.rs` | messages, written through glibc's `stdout` and `stderr` (`fuse_log()` here only ever prints to stderr) |
| `crates/fuse/src/sys.rs` | every call into C: glibc's own functions where C calls them (`getopt_long`, `getmntent`, `realpath`, `sscanf`, `fgets`...), mounting, `listmount`/`statmount`, `setfsuid`, descriptor passing |
| `crates/fuse/tests/` | differential tests, the harness, and its helpers (`tools/fusedrv.c` stands in for libfuse; `fixtures/fakefs` for the file system program `mount.fuse3` runs; `tools/runas.c`, `secbits.c`, and the wrappers that set the program's `argv` (`argv0.c`), limits (`rlimit.c`), ignored signals (`sigign.c`) and bounding set (`dropbnd.c`) just before it starts) |
| `contrib/gentoo/` | the ebuild, `sys-fs/fuse-3.18.3_p9999` |
| `tools/` | the reference build, `mutate.py`, and `vm-fusecheck.sh` (the packaging rehearsal's check) |

The programs start as C's do: `#![no_main]` with a C `main()`, without the Rust
runtime's start-up, which would ignore SIGPIPE (passed on to `/bin/mount`, and changing
what happens when the socket's other end is gone) and reopen closed standard
descriptors (changing the `fd=` the kernel gets).

## Testing

As in shadow-rs, each case runs the C build and then the port in a private user,
mount, pid, network, UTS and IPC namespace, with the programs installed setuid where the
case says and run as root or as other users. FUSE mounts work in a user namespace (Linux
4.18 and later), so the cases make real mounts:

- Most run the program through `tests/tools/fusedrv.c`, which does what libfuse does
  (a socket pair, `_FUSE_COMMFD`, receiving the descriptor) and reports what came back.
- The `libfuse` cases run the reference's example file systems (`hello`,
  `passthrough`) as a user. libfuse runs `/usr/bin/fusermount3` itself, and the program
  under test is bound there, so they mount, serve, unmount, and with `auto_unmount`
  clean up after a killed file system, as on a real system.

- `mount.fuse3`'s cases run it directly, with `fixtures/fakefs` as the file system
  program: it prints its arguments, ids, capabilities, securebits, environment and
  open descriptors. Its `libfuse` cases mount `hello` the two ways, as root and with
  `drop_privileges` (with and without `setuid=`).

Compared: the exit status, stdout, stderr, what came back over the socket, the mounts
that appeared or went away, `/etc/mtab` (when it's a file), `/etc/mtab.fuselock` and
`/run/mount/utab`, and every system call that matters (`strace -ff`, normalized; run as
root in the namespace, strace keeps a setuid program's privileges, so setuid runs are
traced too). Each phase is also checked with `tools/mutate.py`: every mutant of the
port's logic that makes an observable difference must fail a test.

## Roadmap

1. **Groundwork and fusermount3 (done):** the workspace and harness; all of
   `fusermount3`: its options, `/etc/fuse.conf`, the mount (opening `/dev/fuse`, the
   checks on the mount point and on the options, building the mount data; 3.18.3 uses
   only `mount(2)`), passing the descriptor back over `_FUSE_COMMFD`, unmounting (`-u`,
   `-z`, `-q`), the `/etc/mtab` and utab bookkeeping, and the `auto_unmount` monitor
   (moved here from phase 2: it's part of `fusermount.c`), tested with real libfuse file
   systems too.
2. **mount.fuse3 (done):** the `type#source` forms and `mount.fuse.<type>` names,
   `setuid=`, `drop_privileges` (capabilities, the bounding set, securebits and
   `no_new_privs`, tested in the sandbox, where root has them), and the options it
   drops, adds and passes on, quoted for `/bin/sh`.
3. **Hostile input (done):** `tests/diff_hostile.rs`, on top of what phases 1 and 2
   cover (`mount_max`, `/etc/fuse.conf`, `_FUSE_COMMFD`, `/etc/mtab` as a file):
   - option injection: reserved options, escaped commas, newlines, `=` on flags;
   - mount points in other users' directories, behind symlinks and `/proc/self`,
     unwritable, device nodes, past `PATH_MAX`, or relative to a deleted working
     directory;
   - other users' mounts through every spelling of their path;
   - descriptors 0-2 closed, `RLIMIT_NOFILE`, `RLIMIT_NPROC` and `RLIMIT_FSIZE`,
     SIGPIPE and SIGCHLD ignored, umasks;
   - `LD_*`, `GLIBC_TUNABLES`, `LIBMOUNT_*`, locales, `PATH`, `POSIXLY_CORRECT`;
   - empty and odd `argv`, and `mount.fuse3`'s shell (`BASH_ENV`, `IFS`, quotes).

   A change under the program between its checks and the mount is
   covered by design rather than by a test: for a user, the mount point is
   pinned with an `O_PATH|O_NOFOLLOW` descriptor that the checks and the mount both
   use (a directory through `fchdir()` and `.`, a regular file through
   `/proc/self/fd`), as in C.
4. **Packaging (done):** a Gentoo ebuild that installs the two Rust helpers over C's and
   leaves libfuse as C builds it, and a rehearsal on the test VM. On hydra since
   2026-12-06.

Not planned: libfuse (`libfuse3.so`), CUSE, and fuse 2 (`sys-fs/fuse:0` and its
`fusermount`).

## License

GPL-2.0-only, as `fusermount` and `mount.fuse` (see [LICENSE](LICENSE), upstream's
`GPL2.txt`). The library files the port draws on (`lib/mount_util.c` and the others) are
LGPL-2.1, which allows this.
