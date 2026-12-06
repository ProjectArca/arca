/* Recording assertions for `std/testing`.
 *
 * A failed assertion is counted and reported with the values that differed;
 * the program keeps running so that one run reports every failure, and
 * `arca_test_report` fails the process at the end. Nothing is printed for an
 * assertion that holds.
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "arca_runtime.h"

static _Thread_local int64_t g_checks = 0;
static _Thread_local int64_t g_failures = 0;

int32_t __arca_check_eq(int64_t actual, int64_t expected) {
    g_checks++;
    if (actual == expected) return 1;
    g_failures++;
    printf("  FAIL expected %lld, got %lld\n", (long long)expected, (long long)actual);
    return 0;
}

int32_t __arca_check_eq_str(const char* actual, const char* expected) {
    g_checks++;
    if (actual && expected && strcmp(actual, expected) == 0) return 1;
    g_failures++;
    printf("  FAIL expected \"%s\", got \"%s\"\n", expected ? expected : "(null)",
           actual ? actual : "(null)");
    return 0;
}

int32_t __arca_check_true(int32_t cond, const char* what) {
    g_checks++;
    if (cond) return 1;
    g_failures++;
    printf("  FAIL expected %s\n", what ? what : "the condition to hold");
    return 0;
}

int32_t __arca_check_contains(const char* s, const char* sub) {
    g_checks++;
    if (s && sub && strstr(s, sub)) return 1;
    g_failures++;
    printf("  FAIL expected \"%s\" to contain \"%s\"\n", s ? s : "(null)", sub ? sub : "(null)");
    return 0;
}

int64_t __arca_test_checks(void) { return g_checks; }
int64_t __arca_test_failures(void) { return g_failures; }

/* Prints the result of the checks made so far. Returns the number of failures
 * and exits with status 1 when there is any, so a test process cannot pass
 * with a failed assertion in it. */
int32_t arca_test_report(const char* name) {
    fflush(stdout);
    printf("%s: %lld checks, %lld failed\n", name ? name : "test", (long long)g_checks,
           (long long)g_failures);
    fflush(stdout);
    if (g_failures > 0 || g_checks == 0) {
        if (g_checks == 0) printf("  FAIL no assertion was made\n");
        fflush(stdout);
        _exit(1);
    }
    return 0;
}
