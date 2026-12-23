"""Minimal zero-dependency host example loading libeyes_on_me_ffi via ctypes.

Usage:
    python3 host_demo.py /path/to/libeyes_on_me_ffi.dylib config.example.json
"""
import ctypes
import json
import sys
import time
from pathlib import Path


def load_sdk(lib_path: str) -> ctypes.CDLL:
    lib = ctypes.CDLL(lib_path)
    lib.eyes_version.restype = ctypes.c_char_p
    lib.eyes_string_free.argtypes = [ctypes.c_void_p]

    lib.eyes_agent_create.argtypes = [
        ctypes.c_char_p,
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.POINTER(ctypes.c_void_p),
    ]
    lib.eyes_agent_create.restype = ctypes.c_void_p
    lib.eyes_agent_start.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
    lib.eyes_agent_start.restype = ctypes.c_int32
    lib.eyes_agent_stop.argtypes = [ctypes.c_void_p]
    lib.eyes_agent_stop.restype = ctypes.c_int32
    lib.eyes_agent_diagnostics_json.argtypes = [ctypes.c_void_p]
    lib.eyes_agent_diagnostics_json.restype = ctypes.c_void_p
    lib.eyes_agent_destroy.argtypes = [ctypes.c_void_p]
    return lib


def take_c_string(lib: ctypes.CDLL, ptr: int) -> str:
    if not ptr:
        return ""
    try:
        return ctypes.cast(ptr, ctypes.c_char_p).value.decode("utf-8", errors="replace")
    finally:
        lib.eyes_string_free(ptr)


def main() -> None:
    if len(sys.argv) < 3:
        print("Usage: python3 host_demo.py <lib_path> <config.json>", file=sys.stderr)
        sys.exit(2)

    lib = load_sdk(sys.argv[1])
    cfg_bytes = Path(sys.argv[2]).read_bytes()
    print("Eyes on Me SDK version:", lib.eyes_version().decode("utf-8"))

    err = ctypes.c_void_p()
    handle = lib.eyes_agent_create(cfg_bytes, None, None, ctypes.byref(err))
    if not handle:
        raise RuntimeError(f"eyes_agent_create failed: {take_c_string(lib, err.value)}")

    try:
        rc = lib.eyes_agent_start(handle, ctypes.byref(err))
        if rc != 0:
            raise RuntimeError(f"eyes_agent_start failed ({rc}): {take_c_string(lib, err.value)}")

        print("Turnkey agent running; press Ctrl+C to stop.")
        while True:
            time.sleep(5)
            diag = take_c_string(lib, lib.eyes_agent_diagnostics_json(handle))
            print("Diagnostics:", json.loads(diag))
    except KeyboardInterrupt:
        pass
    finally:
        lib.eyes_agent_stop(handle)
        lib.eyes_agent_destroy(handle)


if __name__ == "__main__":
    main()
