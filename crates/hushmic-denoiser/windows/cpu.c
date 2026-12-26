/* The processor features the native engine asks for (see cpu.h). */
#include "cpu.h"
#include <cpuid.h>
#include <string.h>

/* The system saves the AVX registers of a thread that is switched out. */
static int system_saves_avx(unsigned leaf1_ecx) {
    unsigned low, high;
    if (!(leaf1_ecx & (1u << 27))) return 0; /* no OSXSAVE: XGETBV would fault */
    __asm__ volatile("xgetbv" : "=a"(low), "=d"(high) : "c"(0));
    (void)high;
    return (low & 6) == 6;
}

/* For the tests, which run both kernel sets on any processor: this thread's
   answer about AVX-VNNI (1 yes, 0 no, -1 the processor's own). */
static _Thread_local int avx_vnni_is = -1;

void hushmic_cpu_avx_vnni_is(int answer) { avx_vnni_is = answer; }

int hushmic_cpu_supports(const char *feature) {
    unsigned a, b, c, d, c1;
    if (!__get_cpuid(1, &a, &b, &c1, &d) || !system_saves_avx(c1)) return 0;
    if (!strcmp(feature, "fma")) return (c1 >> 12) & 1;
    if (!strcmp(feature, "f16c")) return (c1 >> 29) & 1;
    if (!__get_cpuid_count(7, 0, &a, &b, &c, &d)) return 0;
    if (!strcmp(feature, "avx2")) return (b >> 5) & 1;
    if (!strcmp(feature, "avxvnni"))
        return avx_vnni_is >= 0
                   ? avx_vnni_is
                   : a >= 1 && __get_cpuid_count(7, 1, &a, &b, &c, &d) && ((a >> 4) & 1);
    return 0; /* a feature nobody taught this function: do without it */
}
