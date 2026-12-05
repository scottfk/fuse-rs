# Upstream quirks, kept on purpose

fuse-rs reproduces `fusermount3` and `mount.fuse3` from fuse **3.18.3** (with glibc and,
for `mount.fuse3`, libfuse), as
Gentoo builds them, exactly, including behavior that looks like a bug. Each item here is
marked `QUIRK` in the source. Fixing one is a deliberate, separate change (ideally
upstream as well), not something to slip into the port.

Severity: **high** means a local user can mount, unmount or pass options they
shouldn't; **medium** means it's surprising and user-visible; **low** means it's
cosmetic or hard to hit.

None found so far is high.

## fusermount3: options and the command line

| Severity | Quirk | Where | Test |
|---|---|---|---|
| low | `fsname=` and `subtype=` take `\,` as a comma, so a source or subtype can contain one (`fsname=a\,user_id=0` mounts with the source `a,user_id=0`); it stays in the source field of the mount table, and isn't an option. Reserved options (anything beginning with `fd=`, `rootmode=`, `user_id=` or `group_id=`) are dropped without a message. | `Fm::do_mount` | `h_inj_*` |
| low | `allow_root` passes the `user_allow_other` check and is then refused as an unknown option ("unknown option 'allow_root'", exit 1), for root too and with `user_allow_other` set. libfuse handles `allow_root` itself, so it never sends it. | `Fm::do_mount` | `opt_allow_root_*` |
| low | Options that don't fit in a page are refused with "mount options too long" and `EINVAL`, which the retry for kernels without `group_id` also catches: the message is printed twice, then "mount failed: Invalid argument". | `Fm::do_mount` | `opt_too_long_*` |
| low | An `fsname` that starts with `-` mounts, but skips the `/run/mount/utab` (or `/etc/mtab`) record, with a debug-level message that goes to stderr: "option-like mount argument, skipping mtab update". | `mount_util::add_mount` | `opt_fsname_dash_*` |
| low | A backslash at the end of `fsname=` or `subtype=` is kept (`fsname=a\` gives `a\`). | `get_string_opt` | `opt_fsname_escapes_*` |
| low | `-h` prints the usage to stdout and exits 1. | `usage` | `cli_help_*` |

## fusermount3: the socket (`_FUSE_COMMFD`)

| Severity | Quirk | Where | Test |
|---|---|---|---|
| low | The descriptor number is parsed with `strtol()`: leading blanks and a `+` are accepted, and the `long` is then passed to functions that take an `int`, so `4294967299` is descriptor 3. Messages show the `long`. | `main` | `commfd_leading_space_*`, `commfd_plus_sign_*`, `commfd_truncated_to_int_*` |
| low | With `--auto-unmount` (or `auto_unmount`), a socket on descriptor 0, 1 or 2 makes the program exit 1 without a message, after mounting. | `close_inherited_fds` | `auto_only_commfd_low` |
| low | If the other end is gone before the descriptor is sent, `sendmsg()` raises SIGPIPE, which kills the program (status 141 to its parent), and the mount stays behind: the clean-up after a failed send is never reached. Only with SIGPIPE ignored does it run: "sending file descriptor: Broken pipe" (from `perror()`, without the program's name), the mount is detached, exit 1. | `main` | `commfd_peer_closed_*`, `h_sig_pipe_ignored_peer_closed*` |

## fusermount3: /etc/fuse.conf

| Severity | Quirk | Where | Test |
|---|---|---|---|
| low | `mount_max` is parsed with `sscanf(line, "mount_max = %i")`: the blanks are optional, hex and octal are accepted, and anything after the number is ignored (`mount_max = 0junk` is 0). | `Fm::parse_line` | `conf_mount_max_*` |
| low | A NUL byte in a line hides the rest of the line, and the line then counts as one without a newline: it isn't parsed, the following text is taken as its continuation, and "missing newline at end of file" may be reported. (For a line that *starts* with a NUL, C reads the byte before its buffer; the port takes that as not a newline.) | `Fm::read_conf` | `conf_nul` |
| low | `mount_max` counts every `fuse` mount in the mount namespace (all users', `fuseblk` not included), with `listmount()`; only if that fails does it count the `fuse` and `fuse.*` entries of `/etc/mtab`. | `Fm::count_fuse_fs` | `conf_mount_max_*` |

## fusermount3: unmounting and /etc/mtab

| Severity | Quirk | Where | Test |
|---|---|---|---|
| low | When `/etc/mtab` is a file, a user's mount is found by `user=<name>` only as the *last* option of its entry, and only at the first `user=` in it (fusermount writes it last, so its own entries match). | `Fm::may_unmount` | `mtab_user_entry_*` |
| low | If recording the mount fails after the mount (running `/bin/mount` fails: `fork()` under `RLIMIT_NPROC`, or `waitpid()` with SIGCHLD ignored), the program exits 1 and leaves the caller's mount in place, never sending the descriptor ("Can't clean up mount in a non-racy way"); the caller can unmount it with `-u`. Unmounting the same way unmounts, then exits 1. | `Fm::mount_fuse`, `mount_util::run_helper` | `h_lim_nproc_1*`, `h_sig_chld_ignored_*` |
| low | Root's `-u` unmounts anything, FUSE or not. | `main` | `umount_root_tmpfs` |
| low | When `/etc/mtab` is a file, a failure to open or lock `/etc/mtab.fuselock` is reported and the unmount goes ahead without the lock. | `Fm::unmount_fuse` | `mtab_lock_unwritable` |
| low | If `setuid()` fails in the child forked to run `/bin/mount` or `/bin/umount`, the child returns into the caller's code and carries on as if it were the parent. (It runs with an effective uid of 0, so it can't fail in practice.) | `mount_util::run_helper` | |

## mount.fuse3

| Severity | Quirk | Where | Test |
|---|---|---|---|
| low | `setuid=<user>` for a user with no passwd entry fails with "Failed to setuid to <user>: Success": `getpwnam()` leaves errno at 0, and the message prints it anyway. | `main` | `mf_opt_setuid_unknown` |
| low | `HOME=/root` is set for the file system only if `HOME` is unset *and* there's no `setuid=`; with `setuid=`, the program runs without `HOME`. | `main` | `mf_opt_home_*`, `mf_opt_setuid_home_unset` |
| low | A source without `#` (and no type from `-t` or the program's name) is all type: the program is run without a source argument. | `main` | `mf_cli_type_only` |
| low | `-o` as the last argument, unknown arguments and extra words are ignored without a message. | `main` | `mf_cli_o_missing`, `mf_cli_unknown_args` |
| low | Options are split with `strtok()`, which skips empty ones, so the empty string in the list of options to drop can never match. `dev` and `suid` are added unless `nodev` or `nosuid` is given, even if they're there already (`dev,suid,dev,suid`). | `main` | `mf_opt_empty_pieces`, `mf_opt_dev_suid` |
| low | "Failed to set securebits" has no colon before the error text. | `Mf::drop_and_lock_capabilities` | |

| low | With `drop_privileges`, the mount is made before `/bin/sh` runs; if the shell (or the program) can't start, the mount stays. | `main` | `h_mf_nofile_4_drop`, `mf_sh_missing_drop` |

`mount.fuse3` isn't meant to be setuid (Gentoo installs it 0755). If it were, any user
could use `drop_privileges` to mount at a directory they can write to, as root would
(`mf_user_setuid_installed`), since the capability check sees the capabilities that
setuid root gives.

## Where the port differs

- The port's programs also load `libgcc_s.so.1` (Rust's standard library refers to the
  unwinder, though with `panic=abort` it's never used). It shows only when the dynamic
  loader itself fails: with `RLIMIT_NOFILE` too low to open any library, the error names
  `libgcc_s.so.1` where C's names `libc.so.6`. The tests drop the loader's own system
  calls for this reason.
- Out-of-memory: where C's `malloc()` would fail and print "failed to allocate memory",
  the port aborts. Neither happens in practice; the tests don't lower `RLIMIT_AS`, since
  the two programs' address-space use differs.

