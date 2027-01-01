#!/bin/sh
# Fails on the results of `mimop-icount gate` that do not depend on the host CPU or on a small
# drift: a lost fast path, a large regression, or a gate that stopped before its report.
# usage: check-gate-log.sh <log>
if [ ! -s "$1" ]; then
  echo "::error::icount gate produced no output"
  exit 1
fi
if grep -E 'path guard:|large regression:' "$1"; then
  exit 1
fi
if ! grep -q '^workload ' "$1"; then
  echo "::error::icount gate stopped before its report (see the log above)"
  exit 1
fi
echo "All workloads took their intended paths without a large regression."
