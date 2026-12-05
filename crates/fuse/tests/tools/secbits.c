/*
 * secbits.c - print the process's securebits, for the mount.fuse3 differential tests
 *
 * 20261205 - Created by Claude (claude.ai, Anthropic) - scottfk
 */
#include <stdio.h>
#include <sys/prctl.h>

int main(void)
{
	printf("securebits %#x\n", (unsigned) prctl(PR_GET_SECUREBITS));
	return 0;
}
