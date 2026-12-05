/*
 * sigign.c - ignore signals, then run a program, for the differential tests:
 * sigign SIGNUM[,SIGNUM...] PROGRAM [ARG...]
 *
 * 20261205 - Created by Claude (claude.ai, Anthropic) - scottfk
 */
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char *argv[])
{
	if (argc < 3) {
		fprintf(stderr, "usage: sigign SIGNUM[,SIGNUM...] PROGRAM [ARG...]\n");
		return 2;
	}
	for (char *s = strtok(argv[1], ","); s; s = strtok(NULL, ",")) {
		if (signal(atoi(s), SIG_IGN) == SIG_ERR) {
			perror("sigign: signal");
			return 2;
		}
	}
	execv(argv[2], argv + 2);
	perror("sigign: execv");
	return 127;
}
