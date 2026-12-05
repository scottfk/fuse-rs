//! mount.fuse3, differentially: the forms `mount(8)` runs it in, the options it keeps,
//! drops and adds, `setuid=`, and `drop_privileges` (which mounts through libfuse and
//! runs the file system program with no capabilities).
//!
//! `T/fs` (tests/fixtures/fakefs) stands in for the file system program: it prints its
//! arguments, ids, capabilities, securebits, environment and open descriptors. `T` is
//! first on PATH, so the type is `fs`. Runs as root unless a case says otherwise.

mod common;
use common::{Case, check};

fn mf(name: &str, args: &[&str]) -> Case {
    Case::mount_fuse(name, args)
}

#[test]
fn smoke() {
    let c = check(mf("mf_smoke", &["fs#src", "@T@/mnt"]));
    assert_eq!(c.status, "exit 0", "{c:#?}");
    assert!(c.stdout.contains("arg [src]\narg [@T@/mnt]\narg [-o]\narg [dev,suid]\n"), "{c:#?}");
    assert!(c.stdout.contains("env HOME=/root\n"), "{c:#?}");
    let c = check(mf("mf_smoke_drop", &["fs#src", "@T@/mnt", "-o", "drop_privileges"]));
    assert_eq!(c.status, "exit 0", "{c:#?}");
    assert!(c.stdout.contains("CapEff:\t0000000000000000\n"), "{c:#?}");
    assert!(c.stdout.contains("NoNewPrivs:\t1\n"), "{c:#?}");
    assert!(c.mounts.contains("+ / @T@/mnt "), "{c:#?}");
}

#[test]
fn command_line() {
    for (n, args) in [
        ("no_args", &[][..]),
        ("one_arg", &["fs#src"][..]),
        ("type_source", &["fs#src", "@T@/mnt"][..]),
        ("type_only", &["fs", "@T@/mnt"][..]),
        ("type_empty_source", &["fs#", "@T@/mnt"][..]),
        ("two_hashes", &["fs#a#b", "@T@/mnt"][..]),
        ("empty_type", &["#src", "@T@/mnt"][..]),
        ("empty_source", &["", "@T@/mnt"][..]),
        ("empty_source_with_t", &["", "@T@/mnt", "-t", "fs"][..]),
        ("t", &["src", "@T@/mnt", "-t", "fs"][..]),
        ("t_fuse", &["src", "@T@/mnt", "-t", "fuse.fs"][..]),
        ("t_fuseblk", &["src", "@T@/mnt", "-t", "fuseblk.fs"][..]),
        ("t_fuse_only", &["src", "@T@/mnt", "-t", "fuse"][..]),
        ("t_fuse_dot", &["src", "@T@/mnt", "-t", "fuse."][..]),
        ("t_empty", &["src", "@T@/mnt", "-t", ""][..]),
        ("t_missing", &["src", "@T@/mnt", "-t"][..]),
        ("t_twice", &["src", "@T@/mnt", "-t", "nope", "-t", "fs"][..]),
        ("t_hash_kept", &["a#b", "@T@/mnt", "-t", "fs"][..]),
        ("v", &["fs#src", "@T@/mnt", "-v"][..]),
        ("unknown_args", &["fs#src", "@T@/mnt", "-x", "-n", "extra", "--", "-o"][..]),
        ("o_missing", &["fs#src", "@T@/mnt", "-o"][..]),
        ("o_twice", &["fs#src", "@T@/mnt", "-o", "a", "-o", "b,nodev"][..]),
        ("args_before_mountpoint", &["fs#src", "-o", "ro"][..]),
        ("quotes", &["fs#it's", "@T@/m'nt", "-o", "a'b,'"][..]),
        ("shell_chars", &["fs#$(touch @T@/pwned);`id`", "@T@/a b\"c", "-o", "x=;|&$HOME"][..]),
        ("newline", &["fs#a\nb", "@T@/mnt", "-o", "x\ny"][..]),
        ("relative_mountpoint", &["fs#src", "mnt"][..]),
        ("missing_program", &["nosuchfs#src", "@T@/mnt"][..]),
    ] {
        check(mf(&format!("mf_cli_{n}"), args).post("ls @T@/pwned 2>&1 || :"));
    }
}

#[test]
fn installed_names() {
    for (n, name, args) in [
        ("fuse_type", "mount.fuse.fs", &["src", "@T@/mnt"][..]),
        ("fuse_type_usage", "mount.fuse.fs", &["src"][..]),
        ("fuseblk_type", "mount.fuseblk.fs", &["src", "@T@/mnt"][..]),
        ("fuse_type_hash", "mount.fuse.fs", &["a#b", "@T@/mnt"][..]),
        ("fuse_type_t", "mount.fuse.nope", &["src", "@T@/mnt", "-t", "fs"][..]),
        ("fuse_type_empty_source", "mount.fuse.fs", &["", "@T@/mnt"][..]),
        ("fuse_dot", "mount.fuse.", &["fs#src", "@T@/mnt"][..]),
        ("fuse_dot_usage", "mount.fuse.", &["x"][..]),
        ("fuse", "mount.fuse", &["fs#src", "@T@/mnt"][..]),
        ("other", "fs-helper", &["fs#src", "@T@/mnt"][..]),
    ] {
        check(mf(&format!("mf_name_{n}"), args).installed_as(name));
    }
    // Run through PATH, so argv[0] has no slash.
    check(mf("mf_name_argv0_bare", &[]).installed_as("mount.fuse.fs").command(&[
        "/bin/sh",
        "-c",
        "PATH=@T@/x:$PATH exec mount.fuse.fs src @T@/mnt",
    ]));
}

#[test]
fn options() {
    for (n, o) in [
        ("plain", "rw,allow_other,default_permissions"),
        ("ignored", "user,nofail,nouser,users,auto,noauto,_netdev"),
        ("ignored_mixed", "a,user,b,_netdev,c"),
        ("empty_pieces", ",,a,,b,"),
        ("only_commas", ",,,"),
        ("nodev", "nodev"),
        ("nosuid", "nosuid"),
        ("nodev_nosuid", "nosuid,nodev"),
        ("dev_suid", "dev,suid"),
        ("nodev_twice", "nodev,nodev"),
        ("near_ignored", "users2,noauto=1,_netdev,User"),
        ("setuid_empty", "setuid="),
        ("setuid_root", "setuid=root"),
        ("setuid_alice", "setuid=alice,ro"),
        ("setuid_numeric", "setuid=1000"),
        ("setuid_unknown", "setuid=nosuchuser"),
        ("setuid_twice", "setuid=nosuchuser,setuid=alice"),
        ("setuid_like", "setuidx=alice"),
        ("long", &"a".repeat(5000)),
    ] {
        check(mf(&format!("mf_opt_{n}"), &["fs#src", "@T@/mnt", "-o", o]));
    }
    check(mf("mf_opt_home_set", &["fs#src", "@T@/mnt"]).env("HOME=/elsewhere"));
    check(mf("mf_opt_home_empty", &["fs#src", "@T@/mnt"]).env("HOME="));
    check(mf("mf_opt_setuid_home_unset", &["fs#src", "@T@/mnt", "-o", "setuid=alice"]));
}

#[test]
fn as_user() {
    let alice = |n: &str, args: &[&str]| mf(&format!("mf_user_{n}"), args).user(1000, 1000, &[]);
    check(alice("plain", &["fs#src", "@T@/mnt"]));
    check(alice("setuid_self", &["fs#src", "@T@/mnt", "-o", "setuid=alice"]));
    check(alice("setuid_bob", &["fs#src", "@T@/mnt", "-o", "setuid=bob"]));
    check(alice("drop_privileges", &["fs#src", "@T@/mnt", "-o", "drop_privileges"]));
    // Installed setuid root (it isn't, on hydra): the real uid is still alice's.
    check(alice("setuid_installed", &["fs#src", "@T@/mnt", "-o", "drop_privileges"]).installed("0:0", "4755"));
}

#[test]
fn drop_privileges() {
    for (n, o) in [
        ("plain", "drop_privileges"),
        ("with_options", "drop_privileges,allow_other,default_permissions,fsname=x,ro"),
        ("nodev_nosuid", "nodev,drop_privileges,nosuid"),
        ("twice", "drop_privileges,drop_privileges"),
        ("setuid_alice", "drop_privileges,setuid=alice"),
        ("setuid_unknown", "drop_privileges,setuid=nosuchuser"),
        ("unknown_option", "drop_privileges,nosuchoption"),
        ("bad_value", "drop_privileges,max_read=x"),
    ] {
        check(mf(&format!("mf_drop_{n}"), &["fs#src", "@T@/mnt", "-o", o]));
    }
    check(mf("mf_drop_missing_mountpoint", &["fs#src", "@T@/nope", "-o", "drop_privileges"]));
    check(mf("mf_drop_file_mountpoint", &["fs#src", "@T@/f", "-o", "drop_privileges"]).setup(": >@T@/f"));
    // Capabilities already out of the bounding set are skipped (CAP_CHOWN, and three
    // in a row: CAP_DAC_OVERRIDE to CAP_FOWNER).
    check(
        mf("mf_drop_bounding_partial", &["fs#src", "@T@/mnt", "-o", "drop_privileges"])
            .drop_bounding(&[0, 1, 2, 3, 40]),
    );
    check(mf("mf_drop_type_from_t", &["src", "@T@/mnt", "-t", "fuseblk.fs", "-o", "drop_privileges"]));
    check(
        mf("mf_drop_no_fuse_device", &["fs#src", "@T@/mnt", "-o", "drop_privileges"])
            .setup("mount --bind /dev/null /dev/fuse"),
    );
}

#[test]
fn shell() {
    // /bin/sh can't be run: the error, and the descriptor closed after it.
    let no_sh = |c: Case| c.setup("mount --bind /dev/null /bin/sh");
    check(no_sh(mf("mf_sh_missing", &["fs#src", "@T@/mnt"])));
    check(no_sh(mf("mf_sh_missing_drop", &["fs#src", "@T@/mnt", "-o", "drop_privileges"])));
}

#[test]
fn libfuse() {
    // libfuse's own example file system, mounted by mount.fuse3 the two ways.
    let hello = |n: &str, o: &str| {
        mf(&format!("mf_libfuse_{n}"), &["hello", "@T@/mnt", "-o", o])
            .env("PATH=@REF@/build/example:/usr/sbin:/usr/bin:/sbin:/bin")
            // Untraced: strace would wait for the daemon.
            .no_trace()
            .post("cat @T@/mnt/hello")
            .post("\"$R/bin/runas\" 1000 1000 - /bin/cat @T@/mnt/hello")
            .post("ls -l @T@/mnt | sed 's/ [A-Z][a-z][a-z] .*:.. / DATE /'")
            .post("umount @T@/mnt && echo unmounted")
    };
    check(hello("hello", "ro"));
    check(hello("hello_drop", "drop_privileges"));
    check(hello("hello_drop_setuid", "drop_privileges,setuid=alice"));
}
