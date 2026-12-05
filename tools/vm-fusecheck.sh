#!/bin/bash
# vm-fusecheck.sh - exercise the installed fusermount3 and mount.fuse3 on the test VM, for the packaging rehearsal
#
# 20261205 - Created by Claude (claude.ai, Anthropic) - scottfk
#
# Usage (as root on the VM): vm-fusecheck.sh HELLO OUTFILE
#
# HELLO is libfuse's example/hello, built against the installed libfuse3
# (gcc hello.c $(pkg-config fuse3 --cflags --libs)). Runs the same steps
# whichever build of sys-fs/fuse is installed (C 3.18.3 or fuse-rs), as root
# and as the test user alice, and writes what they print, their exit statuses
# and the FUSE mounts afterward to OUTFILE, so two runs can be diffed.

set -u
hello=$1
out=$2
mnt=/tmp/fusecheck
amnt=/home/alice/fusecheck
fs=/tmp/fusecheck-fs

# Leftovers from an earlier run.
for m in $mnt $amnt; do umount -l $m 2>/dev/null; done
rm -rf $mnt $fs
mkdir -p $mnt $amnt
chown alice: $amnt
cp "$hello" /tmp/fusecheck-hello
chmod 755 /tmp/fusecheck-hello
hello=/tmp/fusecheck-hello
# For mount.fuse3: hello takes no source argument.
hsrc=/tmp/fusecheck-hsrc
printf '#!/bin/sh\nshift\nexec %s "$@"\n' "$hello" >$hsrc
chmod 755 $hsrc
cp /etc/fuse.conf /tmp/fusecheck-fuse.conf

# A stand-in file system program for mount.fuse3: prints how it was run.
cat >$fs <<'EOF'
#!/bin/sh
for a in "$0" "$@"; do printf 'arg [%s]\n' "$a"; done
grep -E '^(Uid|Gid|Groups|Cap(Inh|Prm|Eff|Bnd|Amb)|NoNewPrivs):' /proc/$$/status
env | grep -v -e '^PWD=' -e '^SHLVL=' -e '^_=' | sort | sed 's/^/env /'
for n in 0 1 2 3 4 5 6 7 8 9 10; do
  [ -L /proc/$$/fd/$n ] && printf 'fd %s %s\n' $n "$(readlink /proc/$$/fd/$n | sed 's|^/.*\.out$|OUTFILE|')"
done
exit 0
EOF
chmod 755 $fs

exec 3>"$out"
mounts() { echo "-- mounts" >&3; grep -E ' fuse(blk)?(\.[^ ]*)? ' /proc/self/mounts | sed 's/ id=[0-9]*//' >&3; }
run() { echo "== $*" >&3; "$@" >&3 2>&1 </dev/null; echo "exit $?" >&3; }
as() { local u=$1; shift; echo "== ($u) $*" >&3; su "$u" -s /bin/sh -c "$*" >&3 2>&1 </dev/null; echo "exit $?" >&3; }

for p in /usr/bin/fusermount3 /usr/sbin/mount.fuse3; do
	echo "== mode $p $(stat -L -c '%A %U:%G' $p)" >&3
done
run fusermount3 -V
run fusermount3 -h
run fusermount3
run mount.fuse3
run mount.fuse3 -h

# fusermount3 through libfuse, as a user.
as alice "$hello $amnt && ls -l $amnt && cat $amnt/hello && grep fusecheck /proc/self/mounts | sed 's/ id=[0-9]*//'"
as alice "fusermount3 -u $amnt; fusermount3 -u $amnt"
as alice "$hello -o allow_other $amnt"
as alice "$hello -o auto_unmount $amnt && pkill -KILL -x fusecheck-hello; sleep 1; grep -c fusecheck /proc/self/mounts"
as alice "$hello $mnt; mkdir -p /tmp/fusecheck-a; $hello /root"
as alice "fusermount3 -u /proc/mounts; fusermount3 -u /; fusermount3 -z -u $amnt"
as alice "_FUSE_COMMFD=x fusermount3 $amnt; fusermount3 -o fsname=x,user_id=0 $amnt"
echo 'user_allow_other' >>/etc/fuse.conf
as alice "$hello -o allow_other,default_permissions $amnt && cat $amnt/hello"
as root "cat $amnt/hello"
mounts
as alice "fusermount3 -u $amnt"
cp /tmp/fusecheck-fuse.conf /etc/fuse.conf

# Root, directly and through mount.fuse3.
run $hello -o fsname=rootfs $mnt
run cat $mnt/hello
mounts
run fusermount3 -u $mnt
run mount -t fuse3 $hello $mnt
run cat $mnt/hello
run umount $mnt
run mount.fuse3 "$hsrc#src" $mnt -o ro,allow_other
mounts
run umount $mnt
run mount.fuse3 "$hsrc#src" $amnt -o setuid=alice,allow_other
run cat $amnt/hello
mounts
as alice "fusermount3 -u $amnt"
run mount.fuse3 "$hsrc#src" $mnt -o drop_privileges,fsname=dropped
run cat $mnt/hello
mounts
run umount $mnt
run mount.fuse3 "$hsrc#src" $mnt -o setuid=nosuchuser

# mount.fuse3 with the stand-in: arguments, credentials, environment.
run env -i PATH=/usr/bin:/bin mount.fuse3 "$fs#a source" "$mnt" -o 'rw,dev,suid,x=a b'
run env -i PATH=/usr/bin:/bin HOME=/nowhere mount.fuse3 "$fs#src" "$mnt" -o setuid=alice,nonempty
run env -i PATH=/usr/bin:/bin mount.fuse3 "$fs#src" "$mnt" -o drop_privileges,auto,_netdev,nofail
mounts
umount $mnt 2>/dev/null
run env -i PATH=/usr/bin:/bin mount -t "fuse3" "$fs#src" "$mnt" -o noauto,user=alice
mounts

for m in $mnt $amnt; do umount -l $m 2>/dev/null; done
rm -rf $mnt $fs $hsrc /tmp/fusecheck-a
