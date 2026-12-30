#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""sampler.py in a process of its own, for a machine where only root may take samples and the browser is not root.

Usage: sudo -n python3 sample_root.py PID NAME,NAME... < PIPE

Follows the threads below PID whose names start with one of the NAMEs until its standard input ends, then
writes the samples as JSON to its standard output. until_usable.py starts it when it is not root itself.
"""

import json
import sys

import sampler


def main() -> None:
    samples = sampler.Sampler(int(sys.argv[1]), tuple(sys.argv[2].split(",")))
    samples.start()
    print("ready", flush=True)
    sys.stdin.read()
    samples.stop()
    json.dump({"samples": samples.samples, "lost": samples.lost, "error": samples.error}, sys.stdout)


if __name__ == "__main__":
    main()
