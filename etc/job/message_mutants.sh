#!/bin/sh
# Copyright (c) Preck.Dev
export JOB_RESULTS="${OUT:?}"
export PATH="$PWD/.venv/bin:$PATH"
python3 etc/job/message_mutants.py
