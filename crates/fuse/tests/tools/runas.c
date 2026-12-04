/*
 * runas.c - run a program as another user, for the differential tests
 *
 * 20261204 - Created by Claude (claude.ai, Anthropic) - scottfk
 * 20261204 - Copied from shadow-rs for the fuse-rs tests - Claude - scottfk
 *
 * Usage: runas UID GID GROUPS PROGRAM [ARG...]
 *
 * GROUPS is a comma-separated list of supplementary gids, or "-" for none. Runs as
 * root in the test sandbox: sets the groups, the gid and the uid (real, effective and
 * saved), then execs PROGRAM. A setuid or setgid PROGRAM gets its privileges back
 * from the exec, as it would on a real system.
 */
#define _GNU_SOURCE
#include <grp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv)
{
	gid_t groups[64];
	size_t n = 0;

	if (argc < 5) {
		fprintf(stderr, "usage: runas UID GID GROUPS PROGRAM [ARG...]\n");
		return 120;
	}
	if (strcmp(argv[3], "-") != 0) {
		char *s = argv[3], *tok;
		while ((tok = strsep(&s, ",")) != NULL && n < 64)
			groups[n++] = (gid_t) strtoul(tok, NULL, 10);
	}
	if (setgroups(n, groups) != 0 || setresgid(atoi(argv[2]), atoi(argv[2]), atoi(argv[2])) != 0
	    || setresuid(atoi(argv[1]), atoi(argv[1]), atoi(argv[1])) != 0) {
		perror("runas");
		return 121;
	}
	execv(argv[4], argv + 4);
	perror("runas: exec");
	return 122;
}
