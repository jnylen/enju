#!/bin/bash
export PATH=$PATH:$(/Users/joakimnylen/Work/jnylen/enju/.venv/bin/python -c "import os, ziglang; print(os.path.dirname(ziglang.__file__))")
cargo zigbuild --target x86_64-unknown-linux-gnu --release
