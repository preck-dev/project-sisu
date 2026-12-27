#!/bin/sh
# Copyright (c) Preck.Dev
# The engine tests of size container queries (issue #2176).
set -e
./mach test-unit -p servo -- -E 'binary(container_queries) | binary(container_units)'
