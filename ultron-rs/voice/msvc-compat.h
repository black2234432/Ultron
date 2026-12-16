/* espeak-ng's compatibility headers test `#if __has_include_next(<unistd.h>)`.
 * Visual Studio 2026 rejects that when the macro does not exist, and MSVC
 * cannot define a function-like macro with /D, so this file is force-included
 * (/FI) on Windows. Windows has neither unistd.h nor endian.h: 0 is the truth. */
#ifndef __has_include_next
#define __has_include_next(x) 0
#endif
