#!/usr/bin/env python3
# mutate.py - mutation testing: does the differential suite notice small changes to the port?
#
# 20261204 - Created by Claude (claude.ai, Anthropic) - scottfk
# 20261204 - Added --jobs: parallel workers on copies of the tree - Claude - scottfk
# 20261204 - Fixed stale worker builds: copy without keeping modification times - Claude - scottfk
# 20261205 - Run the mount.fuse3 suite too - Claude - scottfk
# 20261205 - And the hostile-input suite - Claude - scottfk
#
# Usage: tools/mutate.py [--list] [--only N,M,...] [--jobs N] FILE...
#
# For each mutant of the given Rust files (a comparison flipped, && and || swapped, a
# negation dropped, true and false swapped, an integer constant changed, a call
# statement removed), rebuilds and runs `cargo test --release`, with the C outcomes
# cached in target/mutate-c-cache (they don't change). A mutant the tests don't fail
# "survives" and is printed; each survivor is either a gap in the tests or an
# equivalent mutant (the change makes no observable difference). The files are
# restored afterward, also on Ctrl-C. With --jobs N, N workers each mutate their own
# copy of the tree in target/mutants/wK (on the same file system, which the setuid
# tests need not to be nosuid), with their own build and C cache.

import os, re, shutil, subprocess, sys, signal, threading, queue

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

SWAPS = [
    (r'(?<![=!<>])==(?!=)', '!='),
    (r'!=', '=='),
    (r'(?<![<>=-])<=', '<'),
    (r'(?<![<>=-])>=', '>'),
    (r'(?<![<>=-])<(?![<=-])', '<='),
    (r'(?<![<>=-])>(?![>=])', '>='),
    (r'&&', '||'),
    (r'\|\|', '&&'),
    (r'\btrue\b', 'false'),
    (r'\bfalse\b', 'true'),
    (r'(?<![\w.])(\d+)(?![\w.x])', None),
]

SKIP = re.compile(r'^\s*(//|use |#\[|#!\[|pub use |mod |pub mod |\*|/\*)')


def mutants(path):
    lines = open(path).read().split('\n')
    out = []
    for i, line in enumerate(lines):
        if SKIP.match(line) or 'msg!(' in line or line.strip().startswith('"'):
            continue
        code = line.split('//')[0]
        # Don't touch string literals or generics/arrows.
        masked = re.sub(r'"(\\.|[^"\\])*"', lambda m: ' ' * len(m.group(0)), code)
        masked = re.sub(r'b\'(\\.|[^\'\\])\'', lambda m: ' ' * len(m.group(0)), masked)
        for pat, rep in SWAPS:
            for m in re.finditer(pat, masked):
                a, b = m.span()
                if rep is None:
                    n = int(m.group(1))
                    new = n + 1
                    out.append((i, a, b, str(new), f'{m.group(0)} -> {new}'))
                    continue
                if pat.startswith('(?<![<>=-])') and ('<' in pat or '>' in pat):
                    # Comparisons only: not generics (Vec<u8>, Option<&[u8]>), arrows
                    # or closures' |&b|.
                    before, after = code[:a], code[b:]
                    if '->' in code[max(0, a - 1):b + 1] or re.search(r'[\w\]>)]$', before.rstrip()) and not before.endswith(' '):
                        continue
                    if re.match(r'[\w&\[(]', after) and not after.startswith(' '):
                        continue
                out.append((i, a, b, rep, f'{m.group(0)} -> {rep}'))
        m = re.match(r'^(\s*)(if |while |else if )!', code)
        if m:
            k = code.index('!')
            out.append((i, k, k + 1, '', 'drop !'))
        s = code.strip()
        if re.match(r'^(sys::|self\.|err\(|perror\(|[a-z_]+\()[^;]*\);$', s) and not s.startswith(('let ', 'return')):
            out.append((i, 0, len(code), ' ' * (len(code) - len(code.lstrip())) + '();', 'drop call'))
    return lines, out


def run_tests(root=ROOT):
    env = dict(os.environ, FUSE_C_CACHE=os.path.join(root, 'target/mutate-c-cache'),
               FUSE_REFERENCE=os.environ.get('FUSE_REFERENCE', os.path.join(ROOT, '../fuse')))
    b = subprocess.run(['cargo', 'build', '--release', '-q'], cwd=root, env=env, capture_output=True)
    if b.returncode != 0:
        return 'build-fails'
    try:
        t = subprocess.run(['cargo', 'test', '--release', '-q', '--test', 'diff_fusermount', '--test', 'diff_mount_fuse',
                            '--test', 'diff_hostile'], cwd=root, env=env,
                           capture_output=True, timeout=1800)
    except subprocess.TimeoutExpired:
        return 'killed(timeout)'
    return 'killed' if t.returncode != 0 else 'SURVIVED'


def make_worker(k):
    w = os.path.join(ROOT, 'target/mutants', f'w{k}')
    os.makedirs(w, exist_ok=True)
    for name in ['Cargo.toml', 'Cargo.lock', 'rustfmt.toml']:
        if os.path.exists(os.path.join(ROOT, name)):
            shutil.copy2(os.path.join(ROOT, name), w)
    if os.path.exists(os.path.join(w, 'crates')):
        shutil.rmtree(os.path.join(w, 'crates'))
    # Fresh modification times: with the originals', cargo would take a binary built
    # from a worker's last mutant as up to date.
    shutil.copytree(os.path.join(ROOT, 'crates'), os.path.join(w, 'crates'), copy_function=shutil.copy)
    return w


def main():
    args = sys.argv[1:]
    only = None
    listing = '--list' in args
    args = [a for a in args if a != '--list']
    if '--jobs' in args:
        k = args.index('--jobs')
        del args[k:k + 2]
    if '--only' in args:
        k = args.index('--only')
        only = {int(x) for x in args[k + 1].split(',')}
        del args[k:k + 2]
    todo = []
    for f in args:
        lines, ms = mutants(f)
        for m in ms:
            todo.append((f, lines, m))
    if listing:
        for n, (f, lines, (i, a, b, rep, desc)) in enumerate(todo):
            print(f'{n} {os.path.relpath(f, ROOT)}:{i + 1}: {desc}: {lines[i].strip()[:90]}')
        return
    jobs = 1
    if '--jobs' in sys.argv:
        jobs = int(sys.argv[sys.argv.index('--jobs') + 1])
    todo = [(n, t) for n, t in enumerate(todo) if only is None or n in only]
    workers = [make_worker(k) for k in range(jobs)]
    print(f'{len(todo)} mutants, {jobs} workers; warming the C caches...', flush=True)
    for w in workers:
        assert run_tests(w) == 'SURVIVED', f'the unmutated suite must pass in {w}'
    q = queue.Queue()
    for t in todo:
        q.put(t)
    lock = threading.Lock()
    survivors = []

    def work(w):
        while True:
            try:
                n, (f, lines, (i, a, b, rep, desc)) = q.get_nowait()
            except queue.Empty:
                return
            wf = os.path.join(w, os.path.relpath(f, ROOT))
            original = open(wf).read()
            new = lines[:]
            new[i] = lines[i][:a] + rep + lines[i][b:]
            open(wf, 'w').write('\n'.join(new))
            try:
                r = run_tests(w)
            finally:
                open(wf, 'w').write(original)
            with lock:
                if r == 'SURVIVED':
                    survivors.append(n)
                print(f'{n} {r} {os.path.relpath(f, ROOT)}:{i + 1}: {desc}: {lines[i].strip()[:90]}', flush=True)

    threads = [threading.Thread(target=work, args=(w,)) for w in workers]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    print(f'{len(survivors)} survived: {",".join(map(str, sorted(survivors)))}')


if __name__ == '__main__':
    main()
