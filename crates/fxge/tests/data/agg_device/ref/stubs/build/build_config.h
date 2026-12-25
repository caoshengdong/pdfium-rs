// Stub of Chromium's build/build_config.h for the reference build of
// core/fxge/agg: what core/fxcrt's and core/fxge's headers ask of it.
// PDFium's own tree has no copy; the real one comes with //build.
//
// IS_APPLE is 0 whatever the machine: the reference is the device as it is
// on the platforms without a platform font renderer (Linux), on which
// InitPlatform() and DestroyPlatform() do nothing and DrawDeviceText() draws
// nothing. Of what is compiled here, nothing else asks for IS_APPLE but the
// name of a format that the render device, which is not compiled, uses.
#ifndef BUILD_BUILD_CONFIG_H_
#define BUILD_BUILD_CONFIG_H_

#define BUILDFLAG(flag) (BUILDFLAG_INTERNAL_##flag)

#define BUILDFLAG_INTERNAL_IS_APPLE 0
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
