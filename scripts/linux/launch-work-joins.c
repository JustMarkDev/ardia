#define _GNU_SOURCE
#include <dlfcn.h>
#include <pthread.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

static void say(const char *text) { syscall(SYS_write, -1, text, strlen(text)); }

__attribute__((constructor)) static void ready(void) { say("launch-work: ready"); }

int pthread_join(pthread_t thread, void **result) {
  int (*join)(pthread_t, void **) = (int (*)(pthread_t, void **))dlsym(RTLD_NEXT, "pthread_join");
  say("launch-work: join");
  return join(thread, result);
}
