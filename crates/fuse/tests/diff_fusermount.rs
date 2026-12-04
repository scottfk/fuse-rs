//! fusermount3, differentially: options, `/etc/fuse.conf`, mounting and unmounting,
//! as root and as a user (setuid), with the descriptor passed back as libfuse expects,
//! and real libfuse file systems that run it themselves.
//!
//! Users: alice (1000) and bob (1001). `@T@/mnt` is made for every case (root's,
//! unless the case gives it to alice).

mod common;
use common::{Case, check};

/// A case run as root and again as alice.
fn both(name: &str, args: &[&str], f: impl Fn(Case) -> Case) {
    check(f(Case::new(&format!("{name}_root"), args)));
    check(f(Case::new(&format!("{name}_user"), args).alice()));
}

#[test]
fn smoke() {
    let c = check(Case::new("smoke_version", &["-V"]));
    assert_eq!(c.stdout, "fusermount3 version: 3.18.3\n");
    for c in [
        check(Case::new("smoke_root_mount", &["-o", "fsname=x", "@T@/mnt"])),
        check(Case::new("smoke_user_mount", &["-o", "fsname=x", "@T@/mnt"]).alice()),
    ] {
        assert_eq!(c.status, "exit 0", "{c:#?}");
        assert!(c.report.contains("fd: mode 20000 dev 10:229"), "{c:#?}");
        assert!(c.mounts.contains("+ / @T@/mnt "), "{c:#?}");
        assert!(c.ops.contains("mount(\"x\""), "{c:#?}");
    }
}

#[test]
fn command_line() {
    let cases: &[(&str, &[&str])] = &[
        ("version_long", &["--version"]),
        ("help", &["-h"]),
        ("help_long", &["--help"]),
        ("help_after_mountpoint", &["@T@/mnt", "-h"]),
        ("no_args", &[]),
        ("extra_args", &["@T@/mnt", "@T@/other"]),
        ("lazy_without_unmount", &["-z", "@T@/mnt"]),
        ("invalid_short", &["-x", "@T@/mnt"]),
        ("invalid_long", &["--bogus", "@T@/mnt"]),
        ("options_missing_arg", &["-o"]),
        ("comm_fd_missing_arg", &["--comm-fd"]),
        ("ambiguous_long", &["--un", "@T@/mnt"]),
        ("double_dash", &["--", "-u"]),
        ("empty_mountpoint", &[""]),
        ("missing_mountpoint_dir", &["@T@/nonexistent/dir"]),
        ("missing_mountpoint_last", &["@T@/nonexistent"]),
        ("trailing_slashes", &["-o", "fsname=x", "@T@/mnt///"]),
        ("dot_last", &["-o", "fsname=x", "@T@/mnt/."]),
        ("dotdot_last", &["-o", "fsname=x", "@T@/mnt/sub/.."]),
        ("relative", &["-o", "fsname=x", "mnt"]),
        ("options_repeated", &["-o", "fsname=a", "-o", "fsname=b", "@T@/mnt"]),
        ("options_long_form", &["--options=fsname=y", "@T@/mnt"]),
        ("quiet_mount", &["-q", "-o", "fsname=x", "@T@/mnt"]),
    ];
    for (n, args) in cases {
        both(&format!("cli_{n}"), args, |c| c.setup("mkdir -p @T@/mnt/sub"));
    }
    // As root this would mount over the sandbox's own /.
    check(Case::new("cli_all_slashes_user", &["-o", "fsname=x", "///"]).alice());
}

#[test]
fn comm_fd() {
    let cases: &[(&str, &[&str], &[&str])] = &[
        ("old_style", &["-n"], &["@T@/mnt"]),
        ("letters", &["-e", "abc"], &["@T@/mnt"]),
        ("empty", &["-e", ""], &["@T@/mnt"]),
        ("negative", &["-e", "-1"], &["@T@/mnt"]),
        ("not_open", &["-e", "99"], &["@T@/mnt"]),
        ("not_socket", &["-e", "1"], &["@T@/mnt"]),
        ("leading_space", &["-e", " 3"], &["-o", "fsname=x", "@T@/mnt"]),
        ("trailing_space", &["-e", "3 "], &["@T@/mnt"]),
        ("plus_sign", &["-e", "+3"], &["-o", "fsname=x", "@T@/mnt"]),
        ("overflow", &["-e", "99999999999999999999"], &["@T@/mnt"]),
        ("truncated_to_int", &["-e", "4294967299"], &["-o", "fsname=x", "@T@/mnt"]),
        ("option_given", &["-n"], &["--comm-fd=3", "-o", "fsname=x", "@T@/mnt"]),
        ("option_over_env", &["-e", "abc"], &["--comm-fd", "3", "-o", "fsname=x", "@T@/mnt"]),
        ("option_letters", &["-n"], &["--comm-fd=x", "@T@/mnt"]),
        ("moved", &["-c", "7"], &["-o", "fsname=x", "@T@/mnt"]),
        ("stdin", &["-c", "0"], &["-o", "fsname=x", "@T@/mnt"]),
    ];
    for (n, drv, args) in cases {
        both(&format!("commfd_{n}"), args, |c| c.drv(drv));
    }
    // The other end is closed before the descriptor is sent: sendmsg() raises
    // SIGPIPE, which kills the program (C doesn't ignore it).
    both("commfd_peer_closed", &["-o", "fsname=x", "@T@/mnt"], |c| c.drv(&["-x"]));
}

/// Mount options, as root and as alice.
#[test]
fn mount_options() {
    let opts: &[(&str, &str)] = &[
        ("none", ""),
        ("ro", "ro"),
        ("rw", "rw"),
        ("rw_ro", "rw,ro"),
        ("allow_other", "allow_other"),
        ("allow_root", "allow_root"),
        ("default_permissions", "default_permissions"),
        ("max_read", "max_read=4096"),
        ("max_read_empty", "max_read="),
        ("blksize", "blksize=4096"),
        ("fsname", "fsname=foo"),
        ("subtype", "subtype=bar"),
        ("fsname_subtype", "fsname=foo,subtype=bar"),
        ("fsname_escapes", "fsname=a\\,b\\\\c\\"),
        ("subtype_escapes", "subtype=x\\,y"),
        ("fsname_twice", "fsname=x,fsname=y"),
        ("fsname_empty", "fsname="),
        ("fsname_dash", "fsname=-x"),
        ("suid", "suid"),
        ("dev", "dev"),
        ("nosuid_nodev", "nosuid,nodev"),
        ("flags", "exec,noexec,sync,async,noatime,nodiratime,lazytime,relatime,strictatime,dirsync,nosymfollow"),
        ("flags_off", "atime,diratime,nolazytime,norelatime,nostrictatime,symfollow"),
        ("blkdev", "blkdev"),
        ("x_options", "x-foo=bar,fsname=z,x-gvfs-show"),
        ("x_only", "x-foo"),
        ("x_prefix_only", "x-"),
        ("nonempty", "nonempty"),
        ("ignored_kernel", "fd=99,rootmode=1,user_id=5,group_id=5"),
        ("unknown", "foo"),
        ("unknown_after_good", "fsname=x,bar=1"),
        ("large_read", "large_read"),
        ("trailing_comma", "fsname=x,"),
        ("commas_only", ",,"),
        ("leading_comma", ",fsname=x"),
        ("kept_trailing", "default_permissions,"),
        ("case", "RO"),
        ("prefix_of_flag", "nosuidx"),
        ("auto_unmount", "auto_unmount"),
    ];
    for (n, o) in opts {
        both(&format!("opt_{n}"), &["-o", o, "@T@/mnt"], |c| c);
    }
    // Options that only fit in a page once group_id is dropped, and ones that never do.
    let long = format!("max_read={}", "1".repeat(4030));
    both("opt_page_retry", &["-o", &long, "@T@/mnt"], |c| c);
    let longer = format!("max_read={}", "1".repeat(4100));
    both("opt_too_long", &["-o", &longer, "@T@/mnt"], |c| c);
    let fsname = format!("fsname={}", "f".repeat(5000));
    both("opt_long_fsname", &["-o", &fsname, "@T@/mnt"], |c| c);
    // allow_other with user_allow_other.
    let conf = b"user_allow_other\n";
    both("opt_allow_other_allowed", &["-o", "allow_other", "@T@/mnt"], |c| c.etc("fuse.conf", conf));
    both("opt_allow_root_allowed", &["-o", "allow_root", "@T@/mnt"], |c| c.etc("fuse.conf", conf));
}

/// What a user may mount on.
#[test]
fn mount_points() {
    let a = &["-o", "fsname=x", "@T@/p"];
    let alice = |n: &str, setup: &str| {
        check(Case::new(&format!("mp_{n}_user"), a).setuid_user(1000, 1000).setup(setup));
        check(Case::new(&format!("mp_{n}_root"), a).setup(setup));
    };
    alice("own_dir", "mkdir @T@/p && chown 1000:1000 @T@/p");
    alice("root_dir", "mkdir @T@/p");
    alice("group_writable", "mkdir @T@/p && chgrp 1000 @T@/p && chmod 775 @T@/p");
    alice("world_writable", "mkdir @T@/p && chmod 777 @T@/p");
    alice("sticky_root", "mkdir @T@/p && chmod 1777 @T@/p");
    alice("sticky_own", "mkdir @T@/p && chown 1000:1000 @T@/p && chmod 1777 @T@/p");
    alice("own_file", "touch @T@/p && chown 1000:1000 @T@/p");
    alice("root_file", "touch @T@/p");
    alice("root_file_writable", "touch @T@/p && chmod 666 @T@/p");
    alice("fifo", "mkfifo @T@/p && chown 1000:1000 @T@/p");
    alice("symlink_to_own", "mkdir @T@/d && chown 1000:1000 @T@/d && ln -s d @T@/p");
    alice("dangling_symlink", "ln -s nowhere @T@/p");
    alice("missing", ":");
    alice("unreadable_parent", "mkdir -p @T@/q/p && chown 1000:1000 @T@/q/p && chmod 700 @T@/q && ln -s q/p @T@/p");
    alice("tmpfs", "mkdir @T@/p && mount -t tmpfs tmpfs @T@/p && chown 1000:1000 @T@/p");
    alice(
        "over_fuse",
        "mkdir @T@/p && chown 1000:1000 @T@/p && \"$R/bin/fusedrv\" /dev/null -- \"$R/bin/runas\" 1000 1000 - \"$R/x/ref-fusermount3\" -o fsname=under @T@/p",
    );
    check(Case::new("mp_proc_user", &["-o", "fsname=x", "/proc/self/attr/current"]).setuid_user(1000, 1000));
    check(Case::new("mp_proc_root", &["-o", "fsname=x", "/proc/self/attr/current"]));
    check(
        Case::new("mp_mqueue_user", &["-o", "fsname=x", "@T@/mq/q"])
            .setuid_user(1000, 1000)
            .setup("mkdir @T@/mq && mount -t mqueue mqueue @T@/mq && touch @T@/mq/q && chown 1000:1000 @T@/mq/q"),
    );
    check(Case::new("mp_root_symlink", a).setup("mkdir @T@/d && ln -s d @T@/p"));
    // A user not in /etc/passwd.
    check(
        Case::new("mp_unknown_user", &["-o", "fsname=x", "@T@/mnt"])
            .setuid_user(4242, 4242)
            .setup("chown 4242 @T@/mnt"),
    );
}

/// /etc/fuse.conf, read as alice.
#[test]
fn fuse_conf() {
    let confs: &[(&str, &[u8])] = &[
        ("empty", b""),
        ("comments", b"# just a comment\n   # another\n\n"),
        ("allow_other_spaced", b"  user_allow_other  # yes\n"),
        ("allow_other_tab", b"\tuser_allow_other\t\n"),
        ("allow_other_suffix", b"user_allow_otherx\n"),
        ("unknown", b"frobnicate\n"),
        ("mount_max_0", b"mount_max = 0\n"),
        ("mount_max_1", b"mount_max = 1\n"),
        ("mount_max_unlimited", b"mount_max = -1\n"),
        ("mount_max_invalid", b"mount_max = -2\n"),
        ("mount_max_nospace", b"mount_max=0\n"),
        ("mount_max_hex", b"mount_max = 0x0\n"),
        ("mount_max_octal", b"mount_max = 010\n"),
        ("mount_max_junk", b"mount_max = 0junk\n"),
        ("mount_max_none", b"mount_max = \n"),
        ("mount_max_twice", b"mount_max = 0\nmount_max = 5\n"),
        ("missing_newline", b"user_allow_other"),
        ("crlf", b"user_allow_other\r\n"),
        ("nul", b"user_allow_other\0junk\n"),
        ("high_bytes", b"\xff\xfe\n"),
    ];
    for (n, conf) in confs {
        check(Case::new(&format!("conf_{n}"), &["-o", "allow_other", "@T@/mnt"]).alice().etc("fuse.conf", conf));
    }
    let long = [b"x".repeat(300), b"\nuser_allow_other\n".to_vec()].concat();
    check(Case::new("conf_long_line", &["-o", "allow_other", "@T@/mnt"]).alice().etc("fuse.conf", &long));
    let long255 = [b"#".repeat(254), b"\nuser_allow_other\n".to_vec()].concat();
    check(Case::new("conf_line_255", &["-o", "allow_other", "@T@/mnt"]).alice().etc("fuse.conf", &long255));
    let long_last = b"y".repeat(400);
    check(Case::new("conf_long_last_line", &["-o", "fsname=x", "@T@/mnt"]).alice().etc("fuse.conf", &long_last));
    check(Case::new("conf_missing", &["-o", "fsname=x", "@T@/mnt"]).alice().no_etc("fuse.conf"));
    check(Case::new("conf_unreadable", &["-o", "fsname=x", "@T@/mnt"]).alice().setup("chmod 600 /etc/fuse.conf"));
    check(
        Case::new("conf_directory", &["-o", "fsname=x", "@T@/mnt"])
            .alice()
            .no_etc("fuse.conf")
            .setup("mkdir /etc/fuse.conf"),
    );
    check(
        Case::new("conf_symlink_loop", &["-o", "fsname=x", "@T@/mnt"])
            .alice()
            .no_etc("fuse.conf")
            .setup("ln -s fuse.conf /etc/fuse.conf"),
    );
    check(Case::new("conf_root_ignores_max", &["-o", "fsname=x", "@T@/mnt"]).etc("fuse.conf", b"mount_max = 0\n"));
    // mount_max counts the FUSE mounts already there, the host's copies included: the
    // limit is set from the count, one more than it (room for one) or equal to it.
    for (n, extra) in [("under", 1), ("at", 0)] {
        check(
            Case::new(&format!("conf_mount_max_{n}"), &["-o", "fsname=x", "@T@/mnt"])
                .alice()
                .mounted(1000, "m1", "fsname=a")
                .mounted(1001, "m2", "fsname=b,subtype=s")
                .setup(&format!(
                    "n=$(awk '$3 == \"fuse\" || $3 ~ /^fuse\\./' /proc/self/mounts | wc -l); echo \"mount_max = $((n + {extra}))\" >/etc/fuse.conf"
                )),
        );
    }
}

#[test]
fn device() {
    both("dev_null", &["-o", "fsname=x", "@T@/mnt"], |c| c.env("FUSE_KERN_DEVICE=/dev/null"));
    both("dev_missing", &["-o", "fsname=x", "@T@/mnt"], |c| c.env("FUSE_KERN_DEVICE=/nonexistent"));
    both("dev_empty", &["-o", "fsname=x", "@T@/mnt"], |c| c.env("FUSE_KERN_DEVICE="));
    both("dev_dir", &["-o", "fsname=x", "@T@/mnt"], |c| c.env("FUSE_KERN_DEVICE=/tmp"));
    both("dev_symlink", &["-o", "fsname=x", "@T@/mnt"], |c| {
        c.env("FUSE_KERN_DEVICE=@T@/fusedev").setup("ln -s /dev/fuse @T@/fusedev")
    });
    // The device as given, without a source: the source is the device.
    both("dev_source", &["@T@/mnt"], |c| c);
}

#[test]
fn unmount() {
    // Mounts whose file system process is gone, made by the C program in setup.
    check(Case::new("umount_root_of_alice", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a"));
    check(Case::new("umount_root_lazy", &["-u", "-z", "@T@/m"]).mounted(1000, "m", "fsname=a"));
    check(Case::new("umount_root_tmpfs", &["-u", "@T@/m"]).setup("mkdir @T@/m && mount -t tmpfs tmpfs @T@/m"));
    check(Case::new("umount_root_not_mounted", &["-u", "@T@/mnt"]));
    check(Case::new("umount_root_not_mounted_quiet", &["-u", "-q", "@T@/mnt"]));
    check(Case::new("umount_root_missing", &["-u", "@T@/nonexistent"]));
    check(Case::new("umount_root_symlink", &["-u", "@T@/l"]).mounted(1000, "m", "fsname=a").setup("ln -s m @T@/l"));
    check(
        Case::new("umount_root_long_options", &["--unmount", "--lazy", "--quiet", "@T@/m"]).mounted(0, "m", "fsname=a"),
    );
    let alice = |n: &str, args: &[&str]| Case::new(&format!("umount_user_{n}"), args).setuid_user(1000, 1000);
    check(alice("own", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a"));
    check(alice("own_lazy", &["-u", "-z", "@T@/m"]).mounted(1000, "m", "fsname=a"));
    check(alice("own_subtype", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a,subtype=s"));
    check(alice("bobs", &["-u", "@T@/m"]).mounted(1001, "m", "fsname=b"));
    check(alice("bobs_quiet", &["-u", "-q", "@T@/m"]).mounted(1001, "m", "fsname=b"));
    check(alice("roots", &["-u", "@T@/m"]).mounted(0, "m", "fsname=r"));
    check(alice("tmpfs", &["-u", "@T@/m"]).setup("mkdir @T@/m && mount -t tmpfs tmpfs @T@/m"));
    check(alice("not_mounted", &["-u", "@T@/mnt"]));
    check(alice("symlink", &["-u", "@T@/l"]).mounted(1000, "m", "fsname=a").setup("ln -s m @T@/l"));
    check(alice("stacked", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a").mounted(1000, "m", "fsname=b"));
    // Mounted by alice, unmounted by a uid with no passwd entry: refused.
    check(alice("unknown_user", &["-u", "@T@/m"]).user(4242, 4242, &[]).mounted(1000, "m", "fsname=a"));
    // /etc/mtab can't be read, so a user can't show the mount is theirs: refused.
    check(alice("mtab_missing", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a").setup("rm /etc/mtab"));
    // Without the setuid bit, alice's unmount goes straight to umount2().
    check(alice("not_setuid", &["-u", "@T@/m"]).installed("0:0", "755").mounted(1000, "m", "fsname=a"));
    check(alice("not_setuid_quiet", &["-u", "-q", "@T@/m"]).installed("0:0", "755").mounted(1000, "m", "fsname=a"));
}

/// /etc/mtab as a file: fusermount3 locks it and checks it before unmounting, and
/// records mounts through /bin/mount.
#[test]
fn mtab_file() {
    let mtab = |c: Case| c.setup("rm -f /etc/mtab && grep ' @T@/' /proc/self/mounts >/etc/mtab; true");
    check(mtab(Case::new("mtab_root_mount", &["-o", "fsname=x,x-y=z", "@T@/mnt"])));
    check(mtab(Case::new("mtab_user_mount", &["-o", "fsname=x", "@T@/mnt"]).alice()));
    check(mtab(
        Case::new("mtab_user_umount_own", &["-u", "@T@/m"]).setuid_user(1000, 1000).mounted(1000, "m", "fsname=a"),
    ));
    check(mtab(
        Case::new("mtab_user_umount_bobs", &["-u", "@T@/m"]).setuid_user(1000, 1000).mounted(1001, "m", "fsname=b"),
    ));
    check(mtab(Case::new("mtab_root_umount", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a")));
    check(
        Case::new("mtab_user_entry", &["-u", "@T@/m"])
            .setuid_user(1000, 1000)
            .mounted(1000, "m", "fsname=a")
            .setup("rm -f /etc/mtab && printf 'a @T@/m fuse rw,user=alice 0 0\\n' >/etc/mtab"),
    );
    check(
        Case::new("mtab_user_entry_other", &["-u", "@T@/m"])
            .setuid_user(1000, 1000)
            .mounted(1000, "m", "fsname=a")
            .setup("rm -f /etc/mtab && printf 'a @T@/m fuse rw,user=alicex 0 0\\na @T@/m fuse.s rw,xuser=alice 0 0\\n' >/etc/mtab"),
    );
    check(
        Case::new("mtab_user_entry_user_id", &["-u", "@T@/m"])
            .setuid_user(1000, 1000)
            .mounted(1000, "m", "fsname=a")
            .setup("rm -f /etc/mtab && printf 'a @T@/m fuseblk.x user_id=10000 0 0\\na @T@/m fuseblk user_id=1000,x 0 0\\n' >/etc/mtab"),
    );
    check(
        Case::new("mtab_user_entry_only", &["-u", "@T@/m"])
            .setuid_user(1000, 1000)
            .mounted(1000, "m", "fsname=a")
            .setup("rm -f /etc/mtab && printf 'a @T@/m fuse user=alice 0 0\\n' >/etc/mtab"),
    );
    // QUIRK: user= must be the last option.
    check(
        Case::new("mtab_user_entry_first", &["-u", "@T@/m"])
            .setuid_user(1000, 1000)
            .mounted(1000, "m", "fsname=a")
            .setup("rm -f /etc/mtab && printf 'a @T@/m fuse user=alice,rw 0 0\\n' >/etc/mtab"),
    );
    // With stdin closed, the lock file is descriptor 0, which is still unlocked and
    // closed.
    check(
        Case::new("mtab_root_umount_stdin_closed", &["-u", "@T@/m"])
            .mounted(1000, "m", "fsname=a")
            .setup("rm -f /etc/mtab && : >/etc/mtab")
            .drv(&["-C", "0"]),
    );
    check(mtab(Case::new("mtab_no_utab", &["-o", "fsname=x", "@T@/mnt"]).setup("rm /run/mount/utab")));
    check(Case::new("mtab_missing", &["-o", "fsname=x", "@T@/mnt"]).setup("rm /etc/mtab"));
    check(
        Case::new("mtab_lock_unwritable", &["-u", "@T@/m"])
            .mounted(1000, "m", "fsname=a")
            .setup("rm -f /etc/mtab && : >/etc/mtab && mkdir /etc/mtab.fuselock"),
    );
}

#[test]
fn auto_unmount() {
    // fusermount3 stays behind, and unmounts once the descriptor and the socket are
    // closed.
    both("auto_mount", &["-o", "fsname=x,auto_unmount", "@T@/mnt"], |c| c);
    // --auto-unmount alone: wait for the socket to close, then unmount a mount whose
    // connection is gone.
    check(Case::new("auto_only_root", &["--auto-unmount", "@T@/m"]).drv(&["-x"]).mounted(1000, "m", "fsname=a"));
    check(
        Case::new("auto_only_user", &["--auto-unmount", "@T@/m"])
            .setuid_user(1000, 1000)
            .drv(&["-x"])
            .mounted(1000, "m", "fsname=a"),
    );
    check(
        Case::new("auto_only_bobs", &["--auto-unmount", "@T@/m"])
            .setuid_user(1000, 1000)
            .drv(&["-x"])
            .mounted(1001, "m", "fsname=b"),
    );
    check(Case::new("auto_only_not_mounted", &["--auto-unmount", "@T@/mnt"]).setuid_user(1000, 1000).drv(&["-x"]));
    check(
        Case::new("auto_only_tmpfs", &["--auto-unmount", "@T@/m"])
            .drv(&["-x"])
            .setup("mkdir @T@/m && mount -t tmpfs tmpfs @T@/m"),
    );
    check(Case::new("auto_only_no_commfd", &["--auto-unmount", "@T@/mnt"]).drv(&["-n"]));
    check(
        Case::new("auto_only_commfd_low", &["--auto-unmount", "@T@/m"])
            .drv(&["-x", "-c", "2"])
            .mounted(1000, "m", "fsname=a"),
    );
}

/// Real libfuse file systems (the reference's examples), which run
/// /usr/bin/fusermount3 (the program under test) themselves.
#[test]
fn libfuse() {
    let as_alice = |c: Case| c.setup("chown 1000:1000 @T@/mnt").user(1000, 1000, &[]).installed("0:0", "4755");
    let read = "\"$R/bin/runas\" 1000 1000 - /bin/sh -c 'stat -c \"%A %s %n\" @T@/mnt/hello; cat @T@/mnt/hello'";
    check(
        as_alice(Case::new("libfuse_hello", &[]).command(&["@REF@/build/example/hello", "@T@/mnt"]))
            .post(read)
            .post("\"$R/bin/runas\" 1000 1000 - /usr/bin/fusermount3 -u @T@/mnt; echo unmount $?")
            .post("sleep 0.2; grep -c ' @T@/mnt ' /proc/self/mounts"),
    );
    check(
        as_alice(Case::new("libfuse_hello_auto_unmount", &[]).command(&["@REF@/build/example/hello", "-o", "auto_unmount", "@T@/mnt"]))
            .post(read)
            .post("pkill -9 -x hello; i=0; while grep -q ' @T@/mnt ' /proc/self/mounts && [ $i -lt 200 ]; do sleep 0.02; i=$((i+1)); done; grep -c ' @T@/mnt ' /proc/self/mounts"),
    );
    check(
        as_alice(Case::new("libfuse_passthrough_options", &[]).command(&[
            "@REF@/build/example/passthrough",
            "-o",
            "fsname=pt,subtype=pass,default_permissions,ro",
            "@T@/mnt",
        ]))
        .post("\"$R/bin/runas\" 1000 1000 - /bin/sh -c 'ls -d @T@/mnt/etc; grep -c . @T@/mnt/etc/fuse.conf'")
        .post("\"$R/bin/runas\" 1000 1000 - /usr/bin/fusermount3 -u -z @T@/mnt; echo unmount $?"),
    );
    check(as_alice(Case::new("libfuse_allow_other_denied", &[]).command(&[
        "@REF@/build/example/hello",
        "-o",
        "allow_other",
        "@T@/mnt",
    ])));
}
