//! Hostile input, differentially: what a local user can throw at the setuid
//! `fusermount3` (options smuggled past the checks, mount points that aren't what they
//! seem, unmounting other users' mounts, closed descriptors, low limits, odd signal
//! dispositions, umasks, environments and argument vectors), and at `mount.fuse3`.
//!
//! Most cases run as alice (1000) with the program setuid root, as on hydra; bob (1001)
//! is the other user. `@T@/mnt` is alice's.

mod common;
use common::{Case, check};

/// Run as alice, setuid, with `@T@/mnt` hers.
fn alice(name: &str, args: &[&str]) -> Case {
    Case::new(&format!("h_{name}"), args).alice()
}

#[test]
fn injection() {
    let long_flood = ",".repeat(8000);
    for (n, o) in [
        // Reserved: fusermount3 sets these itself, and drops the caller's (anything
        // that begins with them).
        ("user_id", "user_id=0"),
        ("group_id", "group_id=0"),
        ("fd", "fd=0"),
        ("rootmode", "rootmode=40000"),
        ("all_reserved", "fd=5,rootmode=100000,user_id=0,group_id=0"),
        ("reserved_lookalike", "user_idx=0,fdx,rootmodex=1"),
        // Escaped commas count only inside fsname= and subtype=.
        ("fsname_escaped_comma", "fsname=a\\,user_id=0"),
        ("subtype_escaped_comma", "subtype=a\\,user_id=0"),
        ("fsname_escaped_backslash", "fsname=a\\\\,user_id=0"),
        ("max_read_escaped_comma", "max_read=1\\,user_id=0"),
        ("fsname_escaped_allow_other", "fsname=x\\,allow_other"),
        // Characters that matter in the mount table and utab.
        ("fsname_newline", "fsname=a\nb"),
        ("subtype_newline", "subtype=a\nb"),
        ("fsname_blanks", "fsname=a b\tc\\\\d"),
        ("fsname_octal_escape", "fsname=a\\040b"),
        ("fsname_hash", "fsname=a#b"),
        ("subtype_slash", "subtype=../../x"),
        ("option_newline", "ro\nuser_id=0"),
        // Flags with values, and options that only root (or nobody) may give.
        ("allow_other_value", "allow_other=1"),
        ("default_permissions_value", "default_permissions=0"),
        ("ro_value", "ro=1"),
        ("blkdev", "blkdev"),
        ("blkdev_value", "blkdev=1"),
        ("auto_unmount_value", "auto_unmount=1"),
        ("nonempty_value", "nonempty=1"),
        ("suid_dev_exec", "suid,dev,exec"),
        ("context", "context=system_u:object_r:tmp_t:s0"),
        ("nosymfollow", "nosymfollow"),
        ("symfollow", "symfollow"),
        ("max_read_huge", "max_read=99999999999999999999"),
        ("max_read_negative", "max_read=-1"),
        ("blksize", "blksize=4096"),
        ("comma_flood", &long_flood),
    ] {
        check(alice(&format!("inj_{n}"), &["-o", o, "@T@/mnt"]));
    }
    // And as root, for the reserved ones and blkdev (without a block device).
    for (n, o) in [("user_id", "user_id=1000,group_id=1000"), ("blkdev", "blkdev,fsname=/dev/nope")] {
        check(Case::new(&format!("h_inj_root_{n}"), &["-o", o, "@T@/mnt"]));
    }
}

#[test]
fn mount_points() {
    let own = |c: Case, d: &str| c.setup(&format!("chown 1000:1000 {d}"));
    // Alice's directory inside bob's.
    check(
        alice("mp_in_bobs_dir", &["-o", "fsname=x", "@T@/bob/a"])
            .setup("mkdir -m 755 @T@/bob && chown 1001:1001 @T@/bob && mkdir @T@/bob/a && chown 1000:1000 @T@/bob/a"),
    );
    check(
        alice("mp_in_bobs_private_dir", &["-o", "fsname=x", "@T@/bob/a"])
            .setup("mkdir -m 700 @T@/bob && mkdir @T@/bob/a && chown 1000:1000 @T@/bob/a && chown 1001:1001 @T@/bob"),
    );
    check(
        alice("mp_in_bobs_sticky_dir", &["-o", "fsname=x", "@T@/bob/a"])
            .setup("mkdir -m 1777 @T@/bob && chown 1001:1001 @T@/bob && mkdir @T@/bob/a && chown 1000:1000 @T@/bob/a"),
    );
    // Bob's directory inside alice's.
    check(
        alice("mp_bobs_dir_in_own", &["-o", "fsname=x", "@T@/mnt/b"])
            .setup("mkdir @T@/mnt/b && chown 1001:1001 @T@/mnt/b"),
    );
    // Symlinked parents and /proc's links.
    check(alice("mp_symlinked_parent_root", &["-o", "fsname=x", "@T@/l/x"]).setup("ln -s /root @T@/l"));
    check(
        alice("mp_symlinked_parent_own", &["-o", "fsname=x", "@T@/l/sub"])
            .setup("mkdir @T@/mnt/sub && chown 1000:1000 @T@/mnt/sub && ln -s mnt @T@/l"),
    );
    check(alice("mp_symlink_trailing_slash", &["-o", "fsname=x", "@T@/l/"]).setup("ln -s /etc @T@/l"));
    check(alice("mp_proc_cwd", &["-o", "fsname=x", "/proc/self/cwd"]).pre("cd @T@/mnt"));
    check(alice("mp_proc_root", &["-o", "fsname=x", "/proc/self/root"]));
    check(alice("mp_proc_fd", &["-o", "fsname=x", "/proc/self/fd/0"]).pre("exec <@T@/mnt"));
    check(alice("mp_dot_in_own", &["-o", "fsname=x", "."]).pre("cd @T@/mnt"));
    // Her own, but not writable.
    check(alice("mp_own_mode_0", &["-o", "fsname=x", "@T@/mnt"]).setup("chmod 0 @T@/mnt"));
    check(alice("mp_own_mode_500", &["-o", "fsname=x", "@T@/mnt"]).setup("chmod 500 @T@/mnt"));
    // Files that matter.
    for (n, p) in [
        ("dev_null", "/dev/null"),
        ("dev_fuse", "/dev/fuse"),
        ("mount_program", "/bin/mount"),
        ("fuse_conf", "/etc/fuse.conf"),
        ("etc", "/etc"),
        ("root", "/"),
    ] {
        check(alice(&format!("mp_{n}"), &["-o", "fsname=x", p]));
    }
    // Names with newlines, blanks and backslashes (the mount table escapes them).
    let odd = "@T@/m\nx \\t";
    check(own(alice("mp_odd_name", &["-o", "fsname=x", odd]).setup("mkdir \"$(printf '@T@/m\\nx \\\\t')\""), "@T@/m*"));
    // Longer than PATH_MAX, and with a component longer than NAME_MAX.
    let comp = "0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz";
    let deep = format!("@T@/{}", vec![comp; 60].join("/"));
    check(own(
        alice("mp_longer_than_path_max", &["-o", "fsname=x", &deep])
            .setup(&format!("cd @T@ && for i in $(seq 60); do mkdir {comp} && cd {comp} || exit 1; done; cd @T@")),
        &format!("-R @T@/{comp}"),
    ));
    check(alice("mp_name_too_long", &["-o", "fsname=x", &format!("@T@/{}", "x".repeat(300))]));
    // The working directory gone or unreadable, with relative mount points.
    check(alice("mp_cwd_deleted", &["-o", "fsname=x", "x"]).pre("mkdir @T@/gone && cd @T@/gone && rmdir @T@/gone"));
    check(
        alice("mp_cwd_unreadable", &["-o", "fsname=x", "mnt"])
            .setup("mkdir -m 711 @T@/d && ln -s ../mnt @T@/d/mnt")
            .pre("cd @T@/d"),
    );
}

#[test]
fn unmount() {
    let bobs = |n: &str, args: &[&str]| alice(&format!("um_{n}"), args).mounted(1001, "m", "fsname=b");
    check(bobs("symlink_to_bobs", &["-u", "@T@/l"]).setup("ln -s m @T@/l"));
    check(bobs("bobs_dot", &["-u", "@T@/m/."]));
    check(bobs("bobs_slashes", &["-u", "@T@//m//"]));
    check(bobs("bobs_dotdot", &["-u", "@T@/mnt/../m"]));
    check(bobs("bobs_lazy", &["-u", "-z", "@T@/m"]));
    check(bobs("bobs_relative", &["-u", "m"]).pre("cd @T@"));
    check(bobs("parent_of_bobs", &["-u", "@T@"]));
    check(
        alice("um_proc_cwd", &["-u", "/proc/self/cwd"]).mounted(1000, "m", "fsname=a").pre("cd @T@/m 2>/dev/null; :"),
    );
}

#[test]
fn descriptors_and_limits() {
    check(alice("fd_closed_012_mount", &["-o", "fsname=x", "@T@/mnt"]).drv(&["-C", "0,1,2"]));
    check(alice("fd_closed_012_unmount", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a").drv(&["-C", "0,1,2"]));
    check(alice("fd_closed_012_error", &["-o", "nosuchoption", "@T@/mnt"]).drv(&["-C", "0,1,2"]));
    // Low limits, set just before the program. (With 4 or fewer, the socket on 3, the loader
    // fails, naming the first library it can't open: libgcc_s for the port; see QUIRKS.md.)
    for n in [5, 6, 7, 8] {
        check(alice(&format!("lim_nofile_{n}"), &["-o", "fsname=x", "@T@/mnt"]).rlimit(&format!("nofile={n}")));
    }
    check(alice("lim_nofile_5_unmount", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a").rlimit("nofile=5"));
    check(alice("lim_nproc_1", &["-o", "fsname=x", "@T@/mnt"]).rlimit("nproc=1"));
    check(alice("lim_nproc_1_unmount", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a").rlimit("nproc=1"));
    check(alice("lim_fsize_0", &["-o", "fsname=x", "@T@/mnt"]).rlimit("fsize=0"));
    check(
        alice("lim_fsize_0_mtab_file", &["-o", "fsname=x", "@T@/mnt"])
            .setup("rm -f /etc/mtab && : >/etc/mtab")
            .rlimit("fsize=0"),
    );
    check(
        alice("lim_fsize_0_unmount_mtab_file", &["-u", "@T@/m"])
            .mounted(1000, "m", "fsname=a")
            .setup("rm -f /etc/mtab && grep ' @T@/' /proc/self/mounts >/etc/mtab")
            .rlimit("fsize=0"),
    );
}

#[test]
fn signals_and_umask() {
    // With SIGPIPE ignored, a send to a closed socket fails instead of killing the
    // program, and the clean-up after it runs.
    check(
        alice("sig_pipe_ignored_peer_closed", &["-o", "fsname=x", "@T@/mnt"]).sig_ignore(&[libc::SIGPIPE]).drv(&["-x"]),
    );
    check(
        Case::new("h_sig_pipe_ignored_peer_closed_root", &["-o", "fsname=x", "@T@/mnt"])
            .sig_ignore(&[libc::SIGPIPE])
            .drv(&["-x"]),
    );
    // With SIGCHLD ignored, the children for /bin/mount and /bin/umount are reaped by
    // the kernel, and waitpid() fails.
    check(alice("sig_chld_ignored_mount", &["-o", "fsname=x", "@T@/mnt"]).sig_ignore(&[libc::SIGCHLD]));
    check(
        alice("sig_chld_ignored_unmount", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a").sig_ignore(&[libc::SIGCHLD]),
    );
    check(
        alice("sig_chld_ignored_auto_unmount", &["-o", "fsname=x,auto_unmount", "@T@/mnt"])
            .sig_ignore(&[libc::SIGCHLD])
            .drv(&["-x"]),
    );
    check(alice("sig_int_ignored", &["-o", "fsname=x", "@T@/mnt"]).sig_ignore(&[
        libc::SIGINT,
        libc::SIGHUP,
        libc::SIGTERM,
    ]));
    for (n, m) in [("0777", "0777"), ("0", "0")] {
        check(alice(&format!("umask_{n}"), &["-o", "fsname=x", "@T@/mnt"]).pre(&format!("umask {m}")));
        check(
            alice(&format!("umask_{n}_mtab_file"), &["-u", "@T@/m"])
                .mounted(1000, "m", "fsname=a")
                .setup("rm -f /etc/mtab && grep ' @T@/' /proc/self/mounts >/etc/mtab")
                .pre(&format!("umask {m}")),
        );
    }
}

#[test]
fn environment() {
    for (n, e) in [
        ("ld_preload", "LD_PRELOAD=@T@/nope.so"),
        ("ld_library_path", "LD_LIBRARY_PATH=@T@"),
        ("glibc_tunables", "GLIBC_TUNABLES=glibc.malloc.check=3:glibc.malloc.perturb=85"),
        ("malloc_perturb", "MALLOC_PERTURB_=85"),
        ("libmount_debug", "LIBMOUNT_DEBUG=all"),
        ("libmount_mtab", "LIBMOUNT_MTAB=@T@/fake-mtab"),
        ("libmount_utab", "LIBMOUNT_UTAB=@T@/fake-utab"),
        ("lc_all", "LC_ALL=de_DE.UTF-8"),
        ("lang_bogus", "LANG=xx_YY.bogus"),
        ("path_empty", "PATH="),
        ("path_evil", "PATH=@T@/evil"),
        ("ifs", "IFS=/"),
        ("posixly_correct", "POSIXLY_CORRECT=1"),
        ("tmpdir", "TMPDIR=/nonexistent"),
        ("fuse_commfd_spaces", "_FUSE_COMMFD=   "),
    ] {
        check(alice(&format!("env_{n}"), &["-o", "fsname=x", "@T@/mnt"]).env(e));
    }
    // POSIXLY_CORRECT stops option parsing at the mount point.
    check(alice("env_posixly_correct_late_option", &["@T@/mnt", "-u"]).env("POSIXLY_CORRECT=1"));
    check(
        alice("env_libmount_debug_unmount", &["-u", "@T@/m"]).mounted(1000, "m", "fsname=a").env("LIBMOUNT_DEBUG=all"),
    );
    // argv: empty (the kernel passes one empty string instead), an empty name, and
    // odd ones.
    check(alice("argv_none", &[]).argv0("--none"));
    check(alice("argv0_empty", &["-o", "fsname=x", "@T@/mnt"]).argv0(""));
    check(alice("argv0_newline", &["-o", "nosuchoption", "@T@/mnt"]).argv0("fuse\nrmount3"));
    check(alice("argv0_option", &["-o", "nosuchoption", "@T@/mnt"]).argv0("-u"));
}

#[test]
fn mount_fuse3() {
    let mf = |n: &str, args: &[&str]| Case::mount_fuse(&format!("h_mf_{n}"), args);
    check(mf("argv_none", &[]).argv0("--none"));
    check(mf("argv0_empty", &["fs#src", "@T@/mnt"]).argv0(""));
    check(mf("argv0_type_quote", &["src", "@T@/mnt"]).argv0("mount.fuse.fs'x"));
    check(
        mf("bash_env", &["fs#src", "@T@/mnt"])
            .env("BASH_ENV=@T@/evil")
            .env("ENV=@T@/evil")
            .file("evil", b"echo EVIL\n"),
    );
    check(mf("ifs", &["fs#src", "@T@/mnt"]).env("IFS=/"));
    check(mf("type_quote", &["src", "@T@/mnt", "-t", "fs'; echo EVIL; '"]));
    check(mf("type_dash", &["src", "@T@/mnt", "-t", "-c"]));
    check(mf("source_dash", &["fs#-o", "@T@/mnt"]));
    check(mf("mountpoint_dash", &["fs#src", "-o", "-o", "ro"]));
    check(mf("drop_closed_012", &["fs#src", "@T@/mnt", "-o", "drop_privileges"]).pre("exec 0<&- 1>&- 2>&-"));
    check(mf("nofile_4_drop", &["fs#src", "@T@/mnt", "-o", "drop_privileges"]).rlimit("nofile=4"));
}
