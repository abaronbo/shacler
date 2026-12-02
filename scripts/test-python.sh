#!/bin/sh
# Builds the Python extension into .venv and tests it, including a run of
# every W3C validate case compared with the native engine.
#
# Needs: cargo, and python 3.9 or later (or uv, which is used if present).
set -eu
cd "$(dirname "$0")/.."

if [ ! -x .venv/bin/python ]; then
    if command -v uv >/dev/null 2>&1; then
        uv venv .venv
        uv pip install --python .venv/bin/python maturin
    else
        python3 -m venv .venv
        .venv/bin/python -m pip install maturin
    fi
fi

cargo run -q -p shacl-rs-testsuite -- --cases target/validate-cases.json >/dev/null
(cd crates/shacl-rs-py && VIRTUAL_ENV="$PWD/../../.venv" ../../.venv/bin/maturin develop --release)
.venv/bin/python -m unittest discover -s crates/shacl-rs-py/tests -v
