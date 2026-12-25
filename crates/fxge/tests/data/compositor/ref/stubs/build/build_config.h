// Stub of Chromium's build/build_config.h for the reference build of
// core/fxge/dib/cfx_scanlinecompositor.cpp: what core/fxcrt's headers ask of
// it. PDFium's own tree has no copy; the real one comes with //build.
#ifndef BUILD_BUILD_CONFIG_H_
#define BUILD_BUILD_CONFIG_H_

#define BUILDFLAG(flag) (BUILDFLAG_INTERNAL_##flag)

#if defined(__APPLE__)
#define BUILDFLAG_INTERNAL_IS_APPLE 1
#else
#define BUILDFLAG_INTERNAL_IS_APPLE 0
#endif
#define BUILDFLAG_INTERNAL_IS_WIN 0
#define BUILDFLAG_INTERNAL_IS_ANDROID 0

#if defined(__clang__) || defined(__GNUC__)
#define COMPILER_GCC 1
#else
#error "The reference build wants clang or gcc."
#endif

#if defined(__aarch64__)
#define ARCH_CPU_ARM64 1
#elif defined(__x86_64__) || defined(__i386__)
#define ARCH_CPU_X86_FAMILY 1
#endif

#endif  // BUILD_BUILD_CONFIG_H_
