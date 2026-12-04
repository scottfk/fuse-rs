# Security

fuse-rs reimplements `fusermount3`, which is installed setuid root so that any local user
can mount a FUSE file system: it takes a mount point and mount options from the caller,
opens `/dev/fuse`, calls `mount()` as root, and hands the descriptor to the caller's
process. Security bugs here matter, even though this is a hobby project.

## Status and supported versions

fuse-rs is pre-release (0.x). There are no maintained release branches: only the latest
`main` gets fixes.

## What counts as a security issue

- **Mount checks.** A user mounting where C wouldn't let them (a directory they don't own
  or can't write, a sticky directory, a path that changes under the program, a symlink),
  or with options C wouldn't allow (`allow_other` without `user_allow_other`, options
  not on the safe list, or any injected through commas, newlines or `=`).
- **Unmounting** something the caller didn't mount, or doesn't own.
- **Descriptors and privileges.** Leaking a privileged descriptor or privileges to the
  caller, the `auto_unmount` monitor keeping more than it needs, or an environment
  variable changing what the privileged program does.
- **Memory safety.** Unsoundness in the `unsafe` code, or anything reachable from safe
  code that causes undefined behavior.
- **Divergence from upstream that weakens security.** For example, a check C does and
  fuse-rs skips.

Upstream behavior reproduced on purpose is listed in QUIRKS.md. If the same bug is also
in **upstream libfuse**, please report it to the
[libfuse maintainers](https://github.com/libfuse/libfuse/security) as well; upstream's
fix is what fuse-rs will follow.

## How to report

For anything that could be exploited, **please don't put the details in a public issue.**
Email them to me instead:

    scone-void-baggage (at) duck (dot) com

(Replace `(at)` with `@` and `(dot)` with `.`, and remove the spaces.)

If you don't get a reply, open an issue on <https://github.com/scottfk/fuse-rs/issues>
that only says you've sent a security report, without any details.

Useful things to include: the commit you tested, the command line and caller, the mount
point and `/etc/fuse.conf`, what happened, and what C does at the pinned release.

## What to expect

This is a spare-time project, so I can't promise a response time, but I'll acknowledge
security reports as soon as I can, fix confirmed bugs on `main`, and credit you in the
commit unless you'd rather I didn't.
