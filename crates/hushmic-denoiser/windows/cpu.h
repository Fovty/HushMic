/* Included before every source of the native engine on Windows.
 *
 * Clang answers __builtin_cpu_supports from a variable of its own runtime
 * library, which a Rust program on Windows does not link: cpu.c asks the
 * processor instead. */
#ifndef HUSHMIC_WINDOWS_CPU_H
#define HUSHMIC_WINDOWS_CPU_H
#ifndef __ASSEMBLER__
int hushmic_cpu_supports(const char *feature);
#define __builtin_cpu_init() ((void)0)
#define __builtin_cpu_supports(feature) hushmic_cpu_supports(feature)
#endif
#endif
