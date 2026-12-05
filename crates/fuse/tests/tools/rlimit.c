/*
 * rlimit.c - lower resource limits, then run a program, for the differential tests:
 * rlimit RESOURCE=VALUE[,RESOURCE=VALUE...] PROGRAM [ARG...]  (nofile, fsize, nproc)
 *
 * 20261205 - Created by Claude (claude.ai, Anthropic) - scottfk
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/resource.h>

int main(int argc, char *argv[])
{
	if (argc < 3) {
		fprintf(stderr, "usage: rlimit RESOURCE=VALUE[,...] PROGRAM [ARG...]\n");
		return 2;
	}
	for (char *s = strtok(argv[1], ","); s; s = strtok(NULL, ",")) {
		char *eq = strchr(s, '=');
		int res;
		if (!eq)
			return 2;
		*eq = '\0';
		if (strcmp(s, "nofile") == 0)
			res = RLIMIT_NOFILE;
		else if (strcmp(s, "fsize") == 0)
			res = RLIMIT_FSIZE;
		else if (strcmp(s, "nproc") == 0)
			res = RLIMIT_NPROC;
		else
			return 2;
		struct rlimit rl = { strtoul(eq + 1, NULL, 10), strtoul(eq + 1, NULL, 10) };
		if (setrlimit(res, &rl) == -1) {
			perror("rlimit: setrlimit");
			return 2;
		}
	}
	execv(argv[2], argv + 2);
	perror("rlimit: execv");
	return 127;
}
