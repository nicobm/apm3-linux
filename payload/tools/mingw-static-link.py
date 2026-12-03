#!/usr/bin/env python3
"""MinGW linker wrapper: link the C++ runtime statically.

librashader compiles the Slang passes with glslang and SPIRV-Cross, which are
C++.  Their build scripts pass `-lstdc++`, so the MinGW driver picks the shared
import library and the DLL needs `libstdc++-6.dll` beside it.  This wrapper
rewrites that library (and libwinpthread) to the static archive, which keeps
the payload self-contained.

`WAL_MINGW_CC` selects the real cross compiler (the i686 or x86_64 one).
"""

from __future__ import annotations

import os
import subprocess
import sys

STATIC = {"-lstdc++", "-lwinpthread"}


def main() -> int:
    compiler = os.environ.get("WAL_MINGW_CC", "i686-w64-mingw32-gcc")
    args: list[str] = []
    for argument in sys.argv[1:]:
        if argument in STATIC:
            args += ["-Wl,-Bstatic", argument, "-Wl,-Bdynamic"]
        else:
            args.append(argument)
    return subprocess.call([compiler, *args])


if __name__ == "__main__":
    raise SystemExit(main())
