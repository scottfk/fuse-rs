/*
 * dropbnd.c - drop capabilities from the bounding set, then run a program, for the
 * mount.fuse3 differential tests: dropbnd CAP[,CAP...] PROGRAM [ARG...]
 *
 * 20261205 - Created by Claude (claude.ai, Anthropic) - scottfk
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/prctl.h>

int main(int argc, char *argv[])
{
	if (argc < 3) {
		fprintf(stderr, "usage: dropbnd CAP[,CAP...] PROGRAM [ARG...]\n");
		return 2;
	}
	for (char *c = strtok(argv[1], ","); c; c = strtok(NULL, ",")) {
		if (prctl(PR_CAPBSET_DROP, atoi(c)) == -1) {
			perror("dropbnd: PR_CAPBSET_DROP");
			return 2;
		}
	}
	execv(argv[2], argv + 2);
	perror("dropbnd: execv");
	return 127;
}
