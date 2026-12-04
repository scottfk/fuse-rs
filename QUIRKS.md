# Upstream quirks, kept on purpose

fuse-rs reproduces `fusermount3` and `mount.fuse3` from fuse **3.18.3** (with glibc), as
Gentoo builds them, exactly, including behavior that looks like a bug. Each item here is
marked `QUIRK` in the source. Fixing one is a deliberate, separate change (ideally
upstream as well), not something to slip into the port.

Severity: **high** means a local user can mount, unmount or pass options they
shouldn't; **medium** means it's surprising and user-visible; **low** means it's
cosmetic or hard to hit.

None yet: the port starts with phase 1.
