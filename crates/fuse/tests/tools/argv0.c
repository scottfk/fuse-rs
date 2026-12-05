/*
 * argv0.c - run a program with a chosen argv[0], or with no arguments at all, for the
 * differential tests: argv0 NAME PROGRAM [ARG...], or argv0 --none PROGRAM
 *
 * 20261205 - Created by Claude (claude.ai, Anthropic) - scottfk
 */
#include <stdio.h>
#include <string.h>
#include <unistd.h>

extern char **environ;

int main(int argc, char *argv[])
{
	if (argc < 3) {
		fprintf(stderr, "usage: argv0 NAME|--none PROGRAM [ARG...]\n");
		return 2;
	}
	if (strcmp(argv[1], "--none") == 0) {
		char *none[] = { NULL };
		execve(argv[2], none, environ);
	} else {
		char *path = argv[2];
		argv[2] = argv[1];
		execve(path, argv + 2, environ);
	}
	perror("argv0: execve");
	return 127;
}
