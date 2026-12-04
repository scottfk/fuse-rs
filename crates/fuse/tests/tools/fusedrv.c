/*
 * fusedrv.c - stand in for libfuse when it runs fusermount3, for the differential tests
 *
 * 20261204 - Created by Claude (claude.ai, Anthropic) - scottfk
 *
 * Usage: fusedrv REPORT [-n] [-x] [-e VALUE] [-c FD] [-C FDS] -- PROGRAM [ARG...]
 *
 * As libfuse's fuse_mount_fusermount() does: makes a socket pair, runs PROGRAM with
 * one end in _FUSE_COMMFD, and waits on the other for the /dev/fuse descriptor. Then
 * closes the descriptor (the file system "dies"), closes the socket (which ends an
 * auto_unmount wait), waits for PROGRAM and exits with its status (128 + the signal
 * if it was killed).
 *
 * REPORT gets what came back over the socket: the bytes, and what the descriptor
 * is (its type and device).
 *
 *   -n        don't set _FUSE_COMMFD
 *   -x        close the socket at once instead of waiting for a message (what
 *             libfuse's setup_auto_unmount() leaves fusermount3 --auto-unmount to
 *             see when the file system process goes away)
 *   -e VALUE  set _FUSE_COMMFD to VALUE instead of the socket's number
 *   -c FD     move the socket to descriptor FD in the child first
 *   -C FDS    close these descriptors (comma-separated) in the child just before exec
 */
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv)
{
	int sv[2], i, nofd = 0, noread = 0, movefd = -1, status;
	const char *value = NULL, *closefds = NULL;
	FILE *rep;
	pid_t pid;

	if (argc < 3)
		return 120;
	for (i = 2; i < argc && strcmp(argv[i], "--") != 0; i++) {
		if (!strcmp(argv[i], "-n"))
			nofd = 1;
		else if (!strcmp(argv[i], "-x"))
			noread = 1;
		else if (!strcmp(argv[i], "-e") && i + 1 < argc)
			value = argv[++i];
		else if (!strcmp(argv[i], "-c") && i + 1 < argc)
			movefd = atoi(argv[++i]);
		else if (!strcmp(argv[i], "-C") && i + 1 < argc)
			closefds = argv[++i];
		else
			return 120;
	}
	if (i + 1 >= argc)
		return 120;
	if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == -1)
		return 121;
	pid = fork();
	if (pid == -1)
		return 122;
	if (pid == 0) {
		char buf[32];
		int fd = sv[0];

		close(sv[1]);
		if (movefd >= 0 && movefd != fd) {
			dup2(fd, movefd);
			close(fd);
			fd = movefd;
		}
		snprintf(buf, sizeof(buf), "%d", fd);
		if (value)
			setenv("_FUSE_COMMFD", value, 1);
		else if (!nofd)
			setenv("_FUSE_COMMFD", buf, 1);
		if (closefds) {
			char *s = strdup(closefds), *tok;
			for (tok = strtok(s, ","); tok; tok = strtok(NULL, ","))
				close(atoi(tok));
		}
		execv(argv[i + 1], argv + i + 1);
		_exit(127);
	}
	close(sv[0]);

	rep = fopen(argv[1], "w");
	if (!rep)
		return 123;
	for (; !noread;) {
		char byte[16];
		union {
			struct cmsghdr h;
			char b[CMSG_SPACE(sizeof(int) * 4)];
		} cbuf;
		struct iovec iov = { byte, sizeof(byte) };
		struct msghdr msg = { 0 };
		struct cmsghdr *c;
		ssize_t n;

		msg.msg_iov = &iov;
		msg.msg_iovlen = 1;
		msg.msg_control = cbuf.b;
		msg.msg_controllen = sizeof(cbuf.b);
		n = recvmsg(sv[1], &msg, 0);
		if (n == -1 && errno == EINTR)
			continue;
		if (n == -1) {
			fprintf(rep, "recvmsg: %s\n", strerror(errno));
			break;
		}
		fprintf(rep, "bytes: %zd", n);
		for (ssize_t k = 0; k < n; k++)
			fprintf(rep, " %02x", (unsigned char) byte[k]);
		fputc('\n', rep);
		for (c = CMSG_FIRSTHDR(&msg); c; c = CMSG_NXTHDR(&msg, c)) {
			if (c->cmsg_level == SOL_SOCKET && c->cmsg_type == SCM_RIGHTS) {
				int k, nfd = (c->cmsg_len - CMSG_LEN(0)) / sizeof(int);
				for (k = 0; k < nfd; k++) {
					int fd = ((int *) CMSG_DATA(c))[k];
					struct stat st;
					if (fstat(fd, &st) == 0)
						fprintf(rep, "fd: mode %o dev %u:%u\n",
							st.st_mode & S_IFMT,
							major(st.st_rdev), minor(st.st_rdev));
					else
						fprintf(rep, "fd: fstat: %s\n", strerror(errno));
					close(fd);
				}
			}
		}
		if (msg.msg_flags & MSG_CTRUNC)
			fprintf(rep, "control truncated\n");
		/* One message is all libfuse reads. */
		break;
	}
	fclose(rep);
	close(sv[1]);
	if (waitpid(pid, &status, 0) == -1)
		return 124;
	if (WIFEXITED(status))
		return WEXITSTATUS(status);
	return 128 + WTERMSIG(status);
}
