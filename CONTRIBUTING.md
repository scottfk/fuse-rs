# Contributing

Thanks for stopping by. This is a personal project, a Rust port of the mount helpers of
[libfuse](https://github.com/libfuse/libfuse) 3 (`fusermount3` and `mount.fuse3`), that I
tinker with in my spare time, but contributions are welcome. Here's how things work.

## What this project is

fuse-rs aims to be a **drop-in replacement** for those two programs. Given the same
options, `/etc/fuse.conf`, mount point and caller, it should make the same checks, the
same mount, pass the same descriptor back to libfuse, print the same messages and exit
the same way. It is not a redesign: if upstream has an odd edge case, we copy the odd
edge case and list it in QUIRKS.md.

The upstream release we track is pinned in `tools/REFERENCE_TAG`, built the way Gentoo
builds it (see the README). Behavior is checked against a build of that release, not
against the man pages or what seems sensible.

## What's useful to contribute

- **Behavior differences.** If fuse-rs does something different from C at the pinned
  release, that's a bug. Please send the command line, the caller, `/etc/fuse.conf`, the
  mount point and both results. A new differential test case is even better.
- **Quirk fixes, as separate changes.** Fixing something listed in QUIRKS.md is welcome,
  but as its own PR that says which quirk it fixes. Ideally it gets fixed upstream too.
- **Reference bumps.** Moving `tools/REFERENCE_TAG` to a newer upstream release, plus the
  fixes needed so the tests pass again.
- **Documentation.** Corrections or additions, especially install notes for other distros.

## What doesn't fit

- **"Improvements" that change behavior quietly.** New options, changed defaults and
  nicer messages belong upstream in libfuse first. Once they ship in a release, we'll
  match them.
- **New dependencies** without a strong reason. The only outside crate is `libc`.
- **`unsafe` outside the `sys` modules.** If you need a new system call, add a safe
  wrapper there.
- **libfuse itself**, CUSE, or fuse 2.

## Building and testing

You need Rust 1.88 or newer (edition 2024). For the tests you also need a C compiler,
meson and ninja to build upstream libfuse (with liburing for its io-uring option), strace,
unprivileged user namespaces, `/dev/fuse`, a subordinate id range of at least 65536 for
your user in `/etc/subuid` and `/etc/subgid`, and the checkout on a file system that
isn't mounted `nosuid` (the tests install setuid copies inside their user namespace).

```sh
make                # release build
make reference      # build the C reference at the pinned release into ../fuse
make check          # build the reference if needed and run the tests
make clippy         # cargo clippy --all-targets -D warnings
make fmt            # cargo fmt
```

**Before sending a PR, please make sure `make check`, `make clippy` and `make fmt` are
clean.**

### Differential tests

Each case runs the C reference and fuse-rs side by side in private namespaces with their
own `/etc`, making real FUSE mounts with the reference's example file systems, and
compares everything they do: output, exit status, syslog, the mount table, what libfuse
got back, and the system calls on the mount point.

When you fix a difference or change behavior, add cases that cover it, including error
paths and malformed input. `tools/mutate.py --jobs 4 crates/fuse/src/...` checks that
the tests notice small changes to the code you touched (it caches C's outcomes, since
only the port changes); a surviving mutant is either a missing test or a change that
can't be observed.

## Code conventions

- **Port, don't paraphrase.** Each function's doc comment names the upstream function it
  ports. Keep the structure close enough to the C that someone can read the two side by
  side.
- **Bytes, not strings.** Paths and options are `Vec<u8>`/`&[u8]`, as they are in C.
- **Bounds before trust.** Every length and path from the caller is checked against
  upstream's limits before anything is allocated.
- **Mark quirks.** Reproduced upstream bugs get a `QUIRK:` comment in the code and a row
  in QUIRKS.md.
- **Every `unsafe` block gets a `// SAFETY:` comment.** The lints enforce this.
- **US-English spelling** in comments, docs and identifiers, except where a name or string
  must match upstream.
- **Script headers.** Shell scripts, C helpers and the Makefile have a changelog comment
  at the top, one line per change: `YYYYMMDD - <description> - <author>`.

## How to submit changes

The repo lives at <https://github.com/scottfk/fuse-rs>.

1. Fork the repo and create a branch.
2. Make your change, with tests.
3. In the PR description, explain **what** changed and **why**.
4. If you bumped or tested against a different upstream release or kernel, say which.

There's no CLA. Contributions are accepted under the project's license (see
[LICENSE](LICENSE)), the same as upstream's.

## Issues

You can open issues for questions, not just bugs. I can't promise a fast response, but I
do read them.

## Code of conduct

Be straightforward and respectful. That's the whole policy. See
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
