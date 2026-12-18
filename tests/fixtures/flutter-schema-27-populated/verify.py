#!/usr/bin/env python3
"""Check snapshot.sqlite against this directory's manifest.json, which extends the
schema-26 manifest (same rows and values; schema 27 and user_version 27).

Usage: python3 verify.py [path/to/snapshot.sqlite]
"""

import importlib.util
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("verify26", HERE.parent / "flutter-schema-26-populated" / "verify.py")
verify26 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify26)

if __name__ == "__main__":
    sys.exit(verify26.main(HERE))
