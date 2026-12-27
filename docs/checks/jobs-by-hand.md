<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Jobs by hand: the details

The workflow `Job` (`.github/workflows/job.yml`, issue #758) runs one script of a branch on GitHub's standard machines, which are free for a public repository. It is for long work that is no check of a pull request: mutants, Web Platform Tests before and after a change, a probe that has to find a fault. It starts only by hand (`workflow_dispatch`) and no ruleset requires it.

**Everything about it is public**: the branch, the script, the inputs, the log, the summary and the results. Put nothing into them that may not be read by anyone: no secret, no private address or path, nothing that belongs to other people.

**Start it.** Push a branch whose name begins with `job/`, holding your script, and start the workflow on that branch:

```
git push origin HEAD:refs/heads/job/mutants-broker
gh workflow run job.yml --ref job/mutants-broker -f commit="$(git rev-parse HEAD)" \
  -f script=etc/job/mutants.sh -f system=linux -f minutes=120 -f parts=8
gh run list --workflow job.yml --branch job/mutants-broker
gh run watch <run>
gh run download <run> --dir results
git push origin --delete job/mutants-broker
```

The branch must be made from a `dev` that has the workflow. On any other branch, `dev` included, the run is refused: a run for a push to `dev` is the one whose stores the checks take, and a script has no business there. On the Actions page, choose the `job/` branch in "Use workflow from".

| Input | What it is |
| --- | --- |
| `commit` | The full SHA of the commit that is checked out. It need not be the head of the branch, nor hold the workflow. |
| `script` | The path of a `.sh`, `.py` or `.ps1` file in that commit. `.sh` runs in bash (Git's bash on Windows), `.ps1` in PowerShell. |
| `system` | `linux` (`ubuntu-24.04`), `linux-arm` (`ubuntu-24.04-arm`, aarch64) or `windows` (`windows-2022`). |
| `minutes` | The time limit of the script, 1 to 300; 60 if not given. A script that reaches it is ended with everything it started, and the exit code is 124. The job has 45 minutes more for the set-up and the upload. |
| `parts` | 1 to 100, 1 if not given. So many jobs run the script side by side. |

**What the script finds.** It runs in the root of the checkout with `JOB_PART` (from 1), `JOB_PARTS`, `JOB_SYSTEM` and `JOB_RESULTS`. With `parts`, the script takes its share of a long list itself, for example `cargo mutants --shard $((JOB_PART - 1))/$JOB_PARTS`, or every `JOB_PARTS`th directory of Web Platform Tests. What it writes into `$JOB_RESULTS` is kept; a `summary.md` there is shown on the run's page. The tools of the build workflows are installed (`uv`, `cargo-nextest`, `sccache`, and on Linux `cargo-binstall`), `./mach bootstrap` has run on Linux, the crates are fetched on Windows (a script that needs GStreamer runs `.\mach bootstrap-gstreamer`). The checkout is one commit deep: a script that needs another one fetches it (`git fetch --depth 1 origin <SHA>`).

**Compiled crates** come from the store of the unit tests' part ([The parts' own stores](../checks.md#the-parts-own-stores-issue-592)), which a job fetches and never uploads; on `linux-arm` none is fetched, because the checks build for x86-64 only, so a build there starts from nothing. The compiler settings of the build workflows are set, except `RUSTFLAGS`: the checks build with `RUSTFLAGS="-D warnings"`, and only a build with the same value takes their compiles from the cache.

**Disk.** On Linux the programs of the image that a build does not use are deleted first, as in the checks, and on Windows the Android SDK. A debug build of the engine and of the window fits.

**What is kept.** One artefact for each part, `job-part-<n>`, for 7 days: `job.log`, `exit_code.txt` and what the script put there. The run's page shows the exit code, the minutes, `summary.md` and the last lines of the log. A part whose script did not end with 0 is red.

**The branch goes when its run has ended (issue #1286).** `python3 etc/ci/job_branches.py` deletes the branches whose name begins with `job/` if every run on them, of any workflow, has ended, and each was cancelled or ended more than 24 hours ago. A cancelled run therefore does not hold its branch for those 24 hours. A branch with a run that waits or runs stays, and so does one with no run for the commit it points to (it may just have been pushed); no other branch is looked at. The project calls it once a day, with `gh` signed in to an account that may delete branches; nothing in this repository starts it. `--dry-run` prints every `job/` branch with what would happen to it and why, and changes nothing. The log and the results of a run do not need the branch: `gh run view` and `gh run download` work without it for as long as GitHub keeps them. To run a deleted branch's script again, push the branch again.

**At most 32 of these jobs run at once**, over all runs, not counting those on `linux-arm`, which have one group of their own and so run one at a time, so that the checks of pull requests keep their places (on 23 December 2026 at 21:22 CET GitHub ran 107 jobs of this repository at once and 80 waited). There were 16 places until 26 December 2026, when no job of the checks waited for a machine (88 jobs ran) and six parts of jobs by hand waited for a place, one for over an hour; if the checks wait again, the number goes back. Each job waits in one of 32 concurrency groups, its **place** (`queue: max`, up to 100 waiting in each). When a run starts, each of its parts takes the place with the least work before it: the sum of the time limits of the running and waiting parts of this workflow there. The job `Plan` reads them from GitHub, for which it, and no other job, has `actions: read`; a part's name says its place and its job's time limit (`Part 2 (place 7, 105 min)`), and a part of a branch whose `job.yml` is older and names no place is counted in the place of its run number among the first ten, with 105 minutes. A branch made when there were fewer places still uses the first 16 or the first ten only; the `linux-arm` jobs of a branch made when there were 16 take turns with the jobs in place 16 (the seventeenth) and are counted there. If the list cannot be read, each part takes the place of its run number and the log of `Plan` says so. A place is chosen once: a part does not move when another place gets free earlier, and runs started within seconds of each other do not see one another. The work of the workflow's own steps is in `etc/ci/job_run.py`; `python3 etc/ci/job_run.py --self-test` tries it, and the `Style` check runs that.
