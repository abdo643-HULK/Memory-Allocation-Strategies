// https://github.com/playXE/alloca-rs
// https://github.com/libsdl-org/SDL/blob/3e5664a5be5b386c12a394d1cd6f54243b0bf817/include/SDL3/SDL_stdinc.h#L79

#include <stddef.h>
#include <stdint.h>

#ifndef alloca
#ifdef HAVE_ALLOCA_H
#include <alloca.h>
#elif defined(SDL_PLATFORM_NETBSD)
#if defined(__STRICT_ANSI__)
#define SDL_DISABLE_ALLOCA
#else
#include <stdlib.h>
#endif
#elif defined(__GNUC__)
#define alloca __builtin_alloca
#elif defined(_MSC_VER)
#include <malloc.h>
#define alloca _alloca
#elif defined(__WATCOMC__)
#include <malloc.h>
#elif defined(__BORLANDC__)
#include <malloc.h>
#elif defined(__DMC__)
#include <stdlib.h>
#elif defined(SDL_PLATFORM_AIX)
#pragma alloca
#elif defined(__MRC__)
void *alloca(unsigned);
#else
void *alloca(size_t);
#endif
#endif

void c_with_alloca(size_t size, void (*callback)(uint8_t *, void *),
                   void *data) {
#ifdef _MSC_VER
  uint8_t *buffer = _alloca(size);
#else
  uint8_t buffer[size];
#endif

  return callback(&buffer[0], data);
}