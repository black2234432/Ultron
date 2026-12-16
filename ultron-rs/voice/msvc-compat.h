/* Force-included (/FI) on Windows while espeak-ng builds.
 *
 * espeak-ng's compatibility headers <unistd.h> and <endian.h> start with
 * `#if __has_include_next(...)`, which Visual Studio 2026 refuses to compile.
 * Marking those two shims as already included skips them; Windows has no real
 * unistd.h to pull in, and the byte-order helpers espeak-ng uses are given here
 * exactly as its own Windows branch gives them (x86 and ARM are little-endian). */
#ifndef ULTRON_MSVC_COMPAT_H
#define ULTRON_MSVC_COMPAT_H

#define UNISTD_H_COMPAT_SHIM
#define ENDIAN_H_COMPAT_SHIM

#include <stdlib.h>

#define htole16(x) (x)
#define le16toh(x) (x)
#define htole32(x) (x)
#define le32toh(x) (x)
#define htole64(x) (x)
#define le64toh(x) (x)
#define htobe16(x) _byteswap_ushort(x)
#define be16toh(x) _byteswap_ushort(x)
#define htobe32(x) _byteswap_ulong(x)
#define be32toh(x) _byteswap_ulong(x)
#define htobe64(x) _byteswap_uint64(x)
#define be64toh(x) _byteswap_uint64(x)

#endif
