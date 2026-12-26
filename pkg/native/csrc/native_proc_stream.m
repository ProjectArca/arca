// Non-blocking async subprocess stdout line stream for Arca `pkg/native`.
// Used for ACP agents (e.g. Google Antigravity `agy --output-format stream-json`).
// Spawns child process on background dispatch queue, queues NDJSON lines,
// and posts NSEventTypeApplicationDefined to wake the Metal UI event loop (0% idle CPU).

#import <Cocoa/Cocoa.h>
#include <dispatch/dispatch.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>

typedef struct {
    pthread_mutex_t mu;
    char **lines;
    size_t head;
    size_t tail;
    size_t cap;
    pid_t pid;
    int status; // 0=running, 1=done, -1=error
    int cancelled;
} ArcaProcStream;

static void ps_wake_ui(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSEvent *ev = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                         location:NSZeroPoint
                                    modifierFlags:0
                                        timestamp:0
                                     windowNumber:0
                                          context:nil
                                          subtype:2
                                            data1:0
                                            data2:0];
        if (ev) [NSApp postEvent:ev atStart:NO];
    });
}

static void ps_push_line(ArcaProcStream *s, const char *line, size_t len) {
    pthread_mutex_lock(&s->mu);
    if (s->tail - s->head >= s->cap) {
        size_t ncap = s->cap ? s->cap * 2 : 64;
        char **nlines = (char **)malloc(ncap * sizeof(char *));
        size_t cnt = s->tail - s->head;
        for (size_t i = 0; i < cnt; i++) {
            nlines[i] = s->lines[(s->head + i) % s->cap];
        }
        free(s->lines);
        s->lines = nlines;
        s->head = 0;
        s->tail = cnt;
        s->cap = ncap;
    }
    char *copy = (char *)malloc(len + 1);
    if (copy) {
        memcpy(copy, line, len);
        copy[len] = '\0';
        s->lines[s->tail % s->cap] = copy;
        s->tail++;
    }
    pthread_mutex_unlock(&s->mu);
    ps_wake_ui();
}

int64_t arca_native_proc_stream_open(const char *cwd, const char *cmd) {
    if (!cmd || !cmd[0]) return 0;
    ArcaProcStream *s = (ArcaProcStream *)calloc(1, sizeof(ArcaProcStream));
    pthread_mutex_init(&s->mu, NULL);

    int pipefd[2];
    if (pipe(pipefd) != 0) {
        s->status = -1;
        return (int64_t)(intptr_t)s;
    }

    char *cwd_copy = cwd && cwd[0] ? strdup(cwd) : NULL;
    char *cmd_copy = strdup(cmd);

    pid_t pid = fork();
    if (pid == 0) {
        close(pipefd[0]);
        dup2(pipefd[1], STDOUT_FILENO);
        dup2(pipefd[1], STDERR_FILENO);
        close(pipefd[1]);
        if (cwd_copy) {
            (void)chdir(cwd_copy);
        }
        const char *home = getenv("HOME");
        char path_env[2048];
        snprintf(path_env, sizeof(path_env), "%s/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin",
                 home ? home : "/Users");
        setenv("PATH", path_env, 1);
        execl("/bin/sh", "sh", "-c", cmd_copy, (char *)NULL);
        _exit(127);
    }

    free(cwd_copy);
    free(cmd_copy);
    close(pipefd[1]);

    if (pid < 0) {
        close(pipefd[0]);
        s->status = -1;
        return (int64_t)(intptr_t)s;
    }

    s->pid = pid;
    int rfd = pipefd[0];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        FILE *fp = fdopen(rfd, "r");
        if (fp) {
            char *line = NULL;
            size_t cap = 0;
            ssize_t n;
            while ((n = getline(&line, &cap, fp)) > 0) {
                while (n > 0 && (line[n - 1] == '\n' || line[n - 1] == '\r')) n--;
                if (n > 0) ps_push_line(s, line, (size_t)n);
            }
            free(line);
            fclose(fp);
        } else {
            close(rfd);
        }
        int wstatus = 0;
        waitpid(pid, &wstatus, 0);
        pthread_mutex_lock(&s->mu);
        s->pid = 0;
        s->status = 1;
        pthread_mutex_unlock(&s->mu);
        ps_wake_ui();
    });

    return (int64_t)(intptr_t)s;
}

int64_t arca_native_proc_stream_has_line(int64_t h) {
    ArcaProcStream *s = (ArcaProcStream *)(intptr_t)h;
    if (!s) return 0;
    pthread_mutex_lock(&s->mu);
    int64_t has = (s->tail > s->head) ? 1 : 0;
    pthread_mutex_unlock(&s->mu);
    return has;
}

const char *arca_native_proc_stream_poll_line(int64_t h) {
    ArcaProcStream *s = (ArcaProcStream *)(intptr_t)h;
    if (!s) return "";
    static _Thread_local char *last_ret = NULL;
    free(last_ret);
    last_ret = NULL;
    pthread_mutex_lock(&s->mu);
    if (s->tail > s->head) {
        last_ret = s->lines[s->head % s->cap];
        s->lines[s->head % s->cap] = NULL;
        s->head++;
    }
    pthread_mutex_unlock(&s->mu);
    return last_ret ? last_ret : "";
}

int64_t arca_native_proc_stream_status(int64_t h) {
    ArcaProcStream *s = (ArcaProcStream *)(intptr_t)h;
    if (!s) return 1;
    pthread_mutex_lock(&s->mu);
    int64_t st = s->status;
    pthread_mutex_unlock(&s->mu);
    return st;
}

void arca_native_proc_stream_close(int64_t h) {
    ArcaProcStream *s = (ArcaProcStream *)(intptr_t)h;
    if (!s) return;
    pthread_mutex_lock(&s->mu);
    s->cancelled = 1;
    pid_t pid = s->pid;
    pthread_mutex_unlock(&s->mu);
    if (pid > 0) {
        kill(pid, SIGTERM);
    }
}
