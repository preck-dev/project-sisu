<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# 0001: How the Servo fork lives in this repository

- **Status:** proposed; it becomes the decision when its pull request is merged
- **Date:** 9 December 2026
- **Issue:** [#2](https://github.com/Preckster/project-sisu/issues/2)
- **Used by:** #3 (baseline build), #4 (automated checks), #8 (Gitea mirror)
- **Changed:** 9 December 2026, [#25](https://github.com/Preckster/project-sisu/issues/25), by [0002](0002-dev-and-main.md). Pull requests and the monthly Servo merge now land on `dev`, and `main` moves at releases. The places that named `main` as that target say `dev`. The passages that tell what was done earlier, such as the first steps for #3, are as they were.
- **Changed:** 17 December 2026, [#406](https://github.com/Preckster/project-sisu/issues/406), decided by the orchestrator (the owner can reverse it). The merge is no longer tied to Servo's monthly version bump: see [How often](#how-often). The sections that describe the monthly rhythm as it was written are as they were.
- **Corrected:** 22 December 2026, [#559](https://github.com/Preckster/project-sisu/issues/559). Steps 1 and 6 of [A later upstream merge](#a-later-upstream-merge): step 1 still chose the version bump, where "How often" had said since #406 that the target is the newest commit that is a day old and whose checks passed; step 6 removes Servo's files from the paths that are ours by name.
- **Added:** 23 December 2026, [#678](https://github.com/preck-dev/project-sisu/issues/678). [What the merge of 21 December 2026 taught](#what-the-merge-of-21-december-2026-taught). The repository has been at `preck-dev/project-sisu` since 22 December, so the commands to be run and the rule of section 7 name that address. The old one, `Preckster/project-sisu`, forwards; it stays where this record tells what was done or measured.
- **Added:** 24 December 2026, [#937](https://github.com/preck-dev/project-sisu/issues/937). Step 7 of [A later upstream merge](#a-later-upstream-merge): the calls of content processes are logged before and after each merge of Servo.
- **Changed:** 2 January 2027, [#678](https://github.com/preck-dev/project-sisu/issues/678), decided by the owner. A merge is due when 25 of Servo's commits wait, no longer once a month: see [How often](#how-often).
- **Corrected:** 9 December 2026, [#19](https://github.com/Preckster/project-sisu/issues/19). The record had said that workflows cannot run on this fork until the owner enables them. They ran. Cost 5 of section 0, section 6 and the places that depended on them are corrected; the rest is unchanged.

This record describes how Servo's source sits in this repository and how changes from Servo keep arriving. The fork changes Servo's own files from the first day, so the layout is hard to change later.

**How this record came about.** A first draft, written the same day and never merged, found that the repository had been created with the SHA-256 hash algorithm, which cannot exchange commits with Servo.[1] It recommended a new, ordinary SHA-1 repository and argued against a GitHub fork. The owner read it and decided to remake the repository as a GitHub fork of `servo/servo`. That is done, and this record follows the decision. The arguments against a fork are kept in [section 0](#0-the-repository-is-a-github-fork-of-servoservo) as costs, each with the way we live with it.

Numbers in this record were measured on 9 December 2026 with Git 2.47.3 and GitHub CLI 2.46.0 against `github.com`, unless a source is given. Claims taken from documentation carry a number in square brackets that points to the list of sources at the end.

## The decision in brief

| Question | Decision |
| --- | --- |
| Kind of repository | A GitHub fork of `servo/servo`, public, SHA-1. Decided by the owner. See [section 0](#0-the-repository-is-a-github-fork-of-servoservo). |
| History | Servo's full history. It came with the fork: 59,811 commits at the baseline. Nothing is imported, squashed or rewritten. |
| Baseline commit | `5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6` (9 December 2026), where the fork was made. `main` is not moved back to `0ed16f7`. |
| Pristine Servo | The remote `upstream` (`https://github.com/servo/servo.git`, branch `main`) and, inside our own repository, the branch `servo-upstream`, which starts at the baseline. |
| How often | When 25 of Servo's commits wait; earlier when a fix or a conflict-heavy area makes waiting costlier. One merge per target, in order. Changed on 2 January 2027 by [#678](https://github.com/preck-dev/project-sisu/issues/678); before that once a month. See [How often](#how-often). |
| How a merge lands | Through a pull request into `dev` in our repository, merged with a merge commit. GitHub's "Sync fork" button and `gh repo sync` are never used. |
| Our changes | Shown by Git: everything that differs between `servo-upstream` and `dev`. Servo's file headers are left alone; our new files carry the Preck.Dev header. |
| Layout | Servo stays at the root, exactly as upstream lays it out. Our crates live under one new top-level directory, `preck/`, in Servo's Cargo workspace. |
| Branches for our work | Pull requests land on `dev`, the default branch. `main` moves only at a release, by a pull request from `dev` merged with a merge commit. Decided in [0002](0002-dev-and-main.md). |
| Pull requests | Always opened in `Preckster/project-sisu`, never in `servo/servo`, and aimed at `dev`. One rule, in [section 7](#7-the-rule-for-pull-requests). |
| Servo's workflows | Workflows on this fork are treated as active: no setting or step stands between a trigger and a run. Servo's `.github/` was removed from `main` by #15 and stays removed. The branch `servo-upstream` still carries Servo's workflows, and pushing it forward starts none of them ([section 3](#what-a-push-of-servo-upstream-starts)). `mach` and the rest of Servo's tooling are kept. |
| What #3 does first | There is no import any more. #3 publishes `servo-upstream` and removes `.github/` and the pull request template by pull request. |

## 0. The repository is a GitHub fork of `servo/servo`

### What is there today

```console
$ gh api repos/Preckster/project-sisu --jq '{fork, parent: .parent.full_name, visibility, default_branch}'
{"default_branch":"main","fork":true,"parent":"servo/servo","visibility":"public"}
$ gh api repos/Preckster/project-sisu/hash-algorithm
{"hash_algorithm":"sha1"}
```

- The fork was created on 9 December 2026 with Servo's default branch only. It has no tags and none of Servo's other branches (Servo has 168 branches and 19 tags).
- `main` started at Servo's commit `5118b4a` and now carries our first commit on top of it, the community files from [#9](https://github.com/Preckster/project-sisu/pull/9). When this was written, GitHub reported it as 1 commit ahead of `servo:main` and 0 behind.
- Issues #1 to #8 were transferred from the earlier repository with their numbers.
- Settings found: merge commits, squash merging and rebase merging are all allowed; sign-off is required for commits made on the website; private vulnerability reporting, secret scanning and push protection are on; `main` has no branch protection yet; the token given to workflows is read-only by default.

### What the fork gives

- Servo's whole history was there at once. Nothing had to be imported, and GitHub's 2 GiB limit on a single push[2][3] never came into play.
- The hash algorithm is Servo's by construction.
- GitHub shows, on the repository's front page, how many commits `main` is ahead of and behind Servo.
- The page says "forked from servo/servo" under the name, which is the truth and gives Servo its credit.

### What the fork costs, and how we live with each cost

Each cost below was checked against GitHub's documentation, the live repository, or both.

**1. `gh` and the GitHub website aim pull requests at `servo/servo`.**

- *Checked.* In a clone with the two remotes this record prescribes (`origin` for us, `upstream` for Servo) and no default set, `gh` 2.46.0 picked `servo/servo`: `gh repo view` printed `servo/servo`, and `gh issue list` and `gh pr list` showed Servo's. On the website, `https://github.com/Preckster/project-sisu/compare` redirects to `…/compare/servo:main...main`, and `…/compare/main` redirects to `https://github.com/servo/servo/compare/main...Preckster:project-sisu:main`, a page on Servo's repository. GitHub's own instructions for a pull request from a fork start at the upstream repository.[4]
- *How we live with it.* The rule in [section 7](#7-the-rule-for-pull-requests): set the default repository once in every clone, name the repository on every `gh` command, and check the address of every pull request. After `gh repo set-default Preckster/project-sisu` the same clone picked our repository in every test.[5]

**2. Commits are shared across the whole fork network.**

- *Checked.* GitHub: "Commits pushed to any repository in a network can be accessible from other repositories in that network, including the upstream repository", and this holds "even after a fork is deleted".[6] Live: our commit `2274988`, which exists only on our `main`, is served at `https://github.com/servo/servo/commit/22749883a664ec1512b518166caf3f584c77e264` and by `gh api repos/servo/servo/commits/2274988…`. The reverse also holds: a commit from any of Servo's 3,961 forks can be shown under our repository's address.
- *How we live with it.*
  - Everything pushed here is public and permanent from the moment it is pushed, on any branch, even one that is deleted a minute later. Deleting a branch does not take a commit back. The repository is public and the licence requires our changes to Servo's files to be published,[7] so this costs nothing for ordinary work.
  - Secrets never go in a commit. Push protection is on and stays on.
  - A security fix that must stay private until it is announced is not pushed to this repository, on any branch. It is prepared on our Gitea server, or in the temporary private fork that GitHub offers for a draft security advisory.[8] The second route was not tested for this record.
  - A commit belongs to this project only if it can be reached from one of our branches or tags. An address of the form `github.com/Preckster/project-sisu/commit/<id>` proves nothing by itself. Releases are built only from `main` or from our own tags.

**3. The visibility cannot be changed.**

- *Checked.* GitHub: "You cannot change the visibility of a fork by itself."[6]
- *How we live with it.* The repository is meant to be public and to stay public. Work that must be private happens elsewhere (see cost 2). The fork does not depend on Servo staying public: if a public upstream repository is made private, its public forks stay public in a separate network, and if it is deleted, a public fork becomes the new upstream of the network.[6]

**4. "Sync fork" is one click away.** GitHub puts a "Sync fork" button on the front page of every fork.[9] It must never be used here. The reasons and the safeguards are in [section 3](#sync-fork-is-never-used).

**5. Servo's workflows come with the fork, and workflows here run.**

- *Documented, and not what we saw.* GitHub's page on events that trigger workflows says: "Workflows don't run in forked repositories by default. You must enable GitHub Actions in the **Actions** tab of the forked repository."[10] That sentence stands in the page's sections on pull request events, under the heading "Workflows in forked repositories", and the page says nothing more about when a fork's workflows start. Also documented: "When a public repository is forked, scheduled workflows are disabled by default."[11]
- *Observed.* On 9 December 2026 workflows ran on this fork. Nobody is known to have enabled them. The first run was at 15:28 UTC. No cause has been established. The times, the runs and what was checked are in [section 6](#6-servos-workflows-settings-files-and-tooling).
- *How we live with it.* Nothing relies on a gate. Workflows on this fork are treated as active: anything in a workflow file on a branch that a trigger reaches can run. An earlier version of this record, and the first steps of #3, relied on the documented gate. Section 6 says what that changed.

**6. Leaving the fork network is expensive.**

- *Checked.* There are three ways out, and none is cheap.[12] The "Leave fork network" button is offered only when the fork is public, smaller than 1 GB and has no forks of its own; ours is 1.74 GiB. The manual way is to delete the fork, create a new repository of the same name and push everything to it; the new repository "will not retain any of its issues, pull requests, wikis, stars, watchers, comments, child forks, or other metadata". The third way is to ask GitHub Support, whose detachment "can retain issues and pull request history"; the documentation offers it for forks that are private or have forks of their own, and does not say whether it covers one that is only too large. Leaving is permanent in every case: the repository cannot rejoin the network.
- *How we live with it.* We stay. If the costs in this list ever outweigh the benefits, ask GitHub Support first. Failing that, the manual way is known. Issues can be moved to another repository and back; they were moved once already, on 9 December. The history has to be pushed to the new repository in several parts, because the whole of it is close to the 2 GiB limit for one push; four pushes of 179, 624, 345 and 304 MiB worked against a scratch repository for the first draft of this record. Pull requests and their review comments would be lost. Every outside fork of our repository makes leaving harder, so the question should be reopened, if ever, before the project has many contributors.

**7. Forks are left out of GitHub's search by default.**

- *Checked.* GitHub: "By default, forks are not shown in search results." A repository search needs `fork:true`, and a code search needs `is:fork`.[13] Whether GitHub's code search has indexed our fork could not be tested on the day it was created.
- *How we live with it.* Search the code in a clone (`git grep`), or on the Gitea mirror once #8 has set it up. People find the project through its own pages, not through GitHub's search.

**8. Work here does not appear on contributors' GitHub profiles.**

- *Checked.* GitHub: "Commits made in a fork will not count toward your contributions."[14]
- *How we live with it.* Accepted. `CONTRIBUTING.md` may mention it so that nobody is surprised.

**Checked and found not to apply: the parent's push rules.** The first draft listed, as a cost, that push rules set on the parent apply to every fork. GitHub's documentation says so, but push rulesets exist only for private and internal repositories: "With push rulesets, you can block pushes to a private or internal repository and that repository's entire fork network".[15] `servo/servo` is public. Live: `gh api 'repos/Preckster/project-sisu/rulesets?includes_parents=true'` and `gh api repos/Preckster/project-sisu/rules/branches/main` both return `[]`. Servo has two rulesets of its own, "Restrict Branch Creation" and "release branches"; both are branch rulesets and neither reaches our fork. The first forbids creating branches in Servo's repository outside a few name patterns, and creating our branches was not affected. If GitHub ever extends push rulesets to public repositories, the first of the two commands shows whether Servo has set one.

## 1. History: Servo's full history

**Decision.** `main` contains Servo's complete history up to the baseline, 59,811 commits, the first from 8 February 2012. It came with the fork. Nothing is squashed or rewritten, now or at any later merge.

### What it costs

| Command | Downloaded | Time | Use |
| --- | --- | --- | --- |
| `git clone` | 1.73 GiB | about 2 min 15 s | work that needs every file of every commit at hand, and work without a network |
| `git clone --filter=blob:none` | 148 MiB at first, 323 MiB once the files are checked out | 1 min 20 s | everyday work, including upstream merges; all commits are present and file contents are fetched when needed |
| `git clone --depth 1` | 182 MiB | 34 s | automated builds |

These were measured against `servo/servo` at `0ed16f7`, for the first draft; the fork holds the same objects plus 22 commits. A `--filter=blob:none` clone of our own repository at the baseline took 1 min 16 s and came to 343 MiB. The clones ran at 20 to 32 MiB per second.

The checked-out tree is 204,547 files and 719 MiB. Almost all of it is tests: `tests/` holds 201,327 of the files and 672 MiB. Servo's own components are 2,692 files and 42 MiB.

### Against GitHub's limits

| Limit | GitHub's figure | This repository |
| --- | --- | --- |
| Repository size | Recommended maximum of 10 GB on disk;[2] "ideally less than 1 GB, and less than 5 GB is strongly recommended"[16] | 1.74 GiB. Above the ideal, well under both limits. Servo itself is hosted on GitHub at this size. |
| One push | 2 GiB, enforced[2][3] | Not reached in ordinary work: a month of Servo's commits is about 30 MiB. It matters only if the whole history is ever pushed to a new repository (section 0, cost 6). |
| One file | Warning above 50 MiB, blocked above 100 MiB[16] | The largest file anywhere in the history is 39.1 MiB (an old `tests/wpt/meta/MANIFEST.json`). The largest at the baseline is 24.5 MiB. |
| Entries in one directory | 3,000[2] | 1,920 at most |
| Directory depth | 50[2] | 14 at most |
| What a pull request page shows | 250 commits and 300 files[2] | A monthly merge brings about 490 commits and thousands of test files. Its pull request cannot be reviewed in the browser; it is checked with the commands in [A later upstream merge](#a-later-upstream-merge). |

The history grew by 0.35 GiB and 5,870 commits in the twelve months to 8 December 2026.

Two branch protection settings must stay off on `dev` and on `main`, because either would make every upstream merge impossible (for #4):

- **Require linear history** forbids merge commits.[17]
- **Require signed commits** checks every commit a pull request brings in, not only the newest.[17] Of the 59,811 commits, 38,300 carry no signature, and Servo's future commits are not ours to sign. Our own commits are signed; a check can verify exactly those, the commits in `servo-upstream..dev`.

### What full history gives

- **Merges work as Git intends.** With Servo's real commits in `main`, each monthly merge is a three-way merge against the exact upstream state we last took.
- **The history explains the code.** `git blame` and `git log` reach back to the commit and pull request that introduced each line. Replacing HarfBuzz, FreeType, ANGLE, GStreamer and SpiderMonkey means reading a great deal of code we did not write.
- **Regressions can be bisected.** With a month of Servo's commits in the history one by one, `git bisect` finds the one that broke something.
- **Single fixes can be taken early.** A security fix on Servo's `main` can be cherry-picked by its commit id, and the later merge recognises it.
- **Credit stays attached.** Every Servo contributor remains the author of their commits.

## 2. Baseline commit

**Decision.** The baseline is `5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6`, "layout: Remove `writing-mode` hack that forced no orthogonal flows (#50573)", committed to Servo's `main` on 9 December 2026 at 12:04 UTC.[18] It was the tip of Servo's `main` when the fork was made. `main` is **not** moved back to `0ed16f7`, the commit phase 0 measured.[19]

Why `main` stays where it is:

- **Moving it back means a forced push to the default branch of a public repository,** and `main` already carries a commit of ours on top of the baseline (#9). That commit and every branch cut since, this record's included, would have to be rebuilt.
- **`5118b4a` passed Servo's checks exactly as `0ed16f7` did.** GitHub reports 112 successful check runs for each, 163 skipped and none failed, including the Linux, Windows and macOS builds.
- **The difference is small and exactly known.** `0ed16f7` is an ancestor of the baseline, 22 commits earlier, with no merge commits between them. Of the 2,072 files that differ, 2,044 are under `tests/`, 1,422 of them from one synchronisation of the Web Platform Tests. Outside `tests/`, 28 files differ. In Rust code, 20 files changed, with 739 lines added and 439 removed: a net 300 lines against the 572,000 or so lines of Rust that phase 0 counted in Servo's components. Six of the 22 commits are dependency bumps; `windows-sys` went from 0.61 to 0.101. One commit adds a WebRTC backend to the GStreamer media code, which phase 1 replaces in any case. The workspace version is 0.9.0 at both commits.[20]
- **Nothing is lost.** `0ed16f7` is in the history. If the baseline build in #3 behaves differently from what phase 0 saw, `git bisect` has only the 22 commits between the two to search.
- **Moving back would only postpone the same 22 commits** to the first monthly merge.

What we accept: phase 0's figures describe a tree that is 22 commits older than the baseline. Where #3 compares its build with phase 0, it says so and names both commits.

## 3. Tracking upstream

### Where pristine Servo is held

- **Remote `upstream`:** `https://github.com/servo/servo.git`. Only its `main` branch is fetched, and no tags. Servo's `v0.x` tags would sit beside our own release tags and mislead. The remote's push address is disabled, so that nothing can be pushed to Servo from a clone by accident.
- **Branch `servo-upstream`, in our repository:** pristine Servo up to the newest commit we have merged or are merging. It starts at the baseline, `5118b4a`. It only ever moves forward along Servo's `main`. Nobody commits to it. It is pushed directly, without a pull request, because it holds nothing but Servo's commits, which anyone can verify with `git merge-base --is-ancestor origin/servo-upstream upstream/main`.

**Is the branch still needed, now that GitHub can compare a fork with its parent?** Yes. GitHub does compare the two: the front page shows how far `main` is ahead and behind, and `https://github.com/servo/servo/compare/main...Preckster:project-sisu:main` shows the difference.[21] That is useful and costs nothing. The branch is kept for what that comparison does not give:

1. **It records which Servo commit we have merged up to.** GitHub's comparison is against Servo's `main` as it moves, several times a day.
2. **It defines "our commits" for automated checks** as `servo-upstream..dev`, inside our own repository. A check does not have to fetch from `servo/servo`, and a pull request cannot pass unsigned commits off as Servo's, because only commits on the protected branch count as Servo's.
3. **The Gitea mirror then holds the baseline too.** The mirror is not a fork of anything and knows nothing of `github.com/servo`.
4. **It keeps the comparison on our own pages.** `https://github.com/Preckster/project-sisu/compare/servo-upstream...dev` is in our repository. The comparison with the parent is on Servo's repository, on the page GitHub uses to open pull requests against Servo.
5. **It does not depend on Servo's repository** keeping its name, its visibility or its history.

The branch adds no objects to the repository. Its cost is one push a month and one check before that push (step 3 of [A later upstream merge](#a-later-upstream-merge)).

### What a push of `servo-upstream` starts

**Nothing, at `5118b4a`.** With workflows active ([section 6](#6-servos-workflows-settings-files-and-tooling)), the question is whether a push of `servo-upstream` would start any of Servo's 28 workflows. It was worked out from the `on:` blocks of those files on `servo-upstream`, which at the baseline are the files in [22]:

- **Six files have a `push:` trigger, and each limits it to named branches:** `book-export.yml`, `docker.yml`, `main.yml` and `wpt-image.yml` to `main` (`wpt-image.yml` also to `release/**`), `try.yml` to `try`, and `lint-ktfmt.yml` to `gh-readonly-queue/**`. A `branches:` list limits a push trigger to branches with matching names.[10] The name `servo-upstream` is in none of the lists and matches none of the patterns.
- **The other 22 files cannot start on a push.** Their triggers are `workflow_call`, `workflow_dispatch`, `merge_group`, `pull_request`, `pull_request_target` and `schedule`; none uses `create`, `delete` or `workflow_run`. A pull request event needs a pull request, so **no pull request is ever opened from `servo-upstream`**. A scheduled workflow runs only from the default branch,[10] which is `dev` (it was `main` until #25), and neither holds any of Servo's. The documentation says a push trigger "includes workflows that are not merged into the default branch",[10] so for a push to `servo-upstream` the files that count are the ones on that branch.
- **Observed.** The first push of `servo-upstream`, at 15:25:23 UTC on 9 December, started nothing, and `gh api 'repos/Preckster/project-sisu/actions/runs?branch=servo-upstream' --jq .total_count` printed `0` when this was checked. (That filter "returns workflow runs associated with a branch", by "the name of the branch of the push".[51]) That push was a few minutes before the first run of any kind, so it supports the reading from the triggers and does not test it on its own.

This holds only while the files say what they said at `5118b4a`. Servo changes its workflows, and a month of Servo's commits can add a `push:` trigger with no `branches:` list, or one with a pattern that matches. **So the triggers are read again at each target and the result is checked after each push**, as step 3 and step 4 of [A later upstream merge](#a-later-upstream-merge) say. Before the push the triggers at the target are read; after it the run list for the branch and for the pushed commit must be empty. If it is not, nothing is deleted or re-run: tell the owner and read `event` and `path` of the runs.

The pristine branch must never be given a name that Servo's lists contain (`main`, `try`, `release/**`, `gh-readonly-queue/**`). Once #3 has removed Servo's workflows from `main`, `servo-upstream` is the only branch of ours that holds them, and it must stay the only one. Our own workflows live on `dev` and `main`, so a push of `servo-upstream` does not read them.

### How often

**Changed on 2 January 2027 ([#678](https://github.com/preck-dev/project-sisu/issues/678)), by the owner.** A merge is due as soon as **25 commits** of Servo's `main` wait, counted from the last merge:

```sh
git rev-list --count origin/servo-upstream..upstream/main
```

The reason: the merge of 2 January had 116 commits and 55 files in conflict, and many of them came from a few changes that went through many files, such as the one that put a storage key in the place of an origin. Such a change is settled faster alone than among a hundred others, and a fault is found faster among 25 commits. Servo adds about 100 to 150 commits a week, so this is several small merges a week. Everything else stays: one merge per target, in order; the target is a commit whose own checks (the `Result` job) passed; a fix that cannot wait is taken early. The merge of 2 January took the newest such commit, without waiting until it was a day old. What follows is how the rule was before, kept as history.

**Changed on 17 December 2026 ([#406](https://github.com/Preckster/project-sisu/issues/406)).** We merge once a month, at Servo's version bump or at a recent upstream `main` commit whose checks passed, whichever comes first; earlier when a fix or a conflict-heavy area makes waiting costlier. The reason: Servo 0.9.0 was cut on 1 December, before our baseline, so the next bump is in January, about 500 commits away, and the gap grows by about 150 commits a week. Our changes to the same areas (fonts, the process split, the generator) make a late merge harder, not easier. The first merge on this rule is at `482d1b148b1d7796a5eb0fe789cbddd6c7126b63` (Servo's `main`, 16 December 2026, 10:45 UTC), 132 commits after the baseline. The target is the newest `main` commit that is at least a day old and whose own checks (the `Result` job of Servo's `main` workflow) passed. Every merge that does not sit on a version bump says why in its pull request. The rest of this section is the rule as first written, which still holds for a merge at a version bump.

Once a month. Servo releases every month: at the end of the month a commit titled `release: Bump version to X.Y.Z` lands on `main`, and the release branch is cut from it.[23] That commit is our merge target. For the last three releases it is exactly the point where the release branch leaves `main` (`a19af13` for 0.8.0 on 1 November, `b2f84c8` for 0.7.0, `8cdfe46` for 0.6.0). Servo allows itself to cut a release branch from a slightly earlier commit;[23] we take the bump commit on `main` in that case too.

- **One release per merge, in order.** If we fall behind, the releases are merged one after another, never two in one merge. Each merge then matches one set of Servo's release notes and stays small enough to bisect.
- **Not the release tag.** Tags sit on release branches, which carry backports that are not on `main` (2 commits for `v0.8.0`, 21 for `v0.6.0`).
- **The first regular merge** is the bump to 0.10.0, expected around 1 January 2027.
- **Between merges,** a fix that cannot wait is cherry-picked from Servo's `main` with `git cherry-pick -x` and lands as an ordinary pull request. How we notice a security release of the code that we pin, also one that Servo has not taken, and how fast we mean to release it, is in [security-releases.md](../security-releases.md).

### How a merge lands

Every upstream merge goes through a pull request into `dev` in our repository like any other change, with one difference: **the pull request is merged with a merge commit** (`gh pr merge <number> --merge --repo Preckster/project-sisu`). Squashing or rebasing it would throw away the link to Servo's history. This was checked in a scratch clone for the first draft: after a squash merge of 22 upstream commits, Git still counted all 22 as unmerged, so the next merge would start from the old state and conflict with itself. GitHub's rebase option is also limited to 100 commits.[2] All other pull requests into `dev` are squashed, so `dev` reads as one commit per change of ours plus one merge per month. A release, the pull request from `dev` into `main`, is merged with a merge commit as well, for the same reason ([0002](0002-dev-and-main.md)).

"Allow merge commits" must therefore stay enabled in the repository settings (it is today).[24]

### "Sync fork" is never used

GitHub offers three ways to pull the parent's commits into a fork without a pull request: the "Sync fork" button on the front page,[9] `gh repo sync`,[25] and the REST call `POST /repos/{owner}/{repo}/merge-upstream`.[26] **None of them may be used on this repository, on any branch.**

- **They write to a branch directly.** The button works on the branch you are looking at, and the default branch, `dev`, is the one a visitor sees first. "Update branch" puts Servo's commits on `dev` or `main` with no pull request, no review and no checks.[9]
- **They take the wrong commit.** They take the tip of Servo's `main` at that moment, not the monthly version bump.
- **They know nothing of the paths that are always ours.** A new file of Servo's under `.github/` would arrive without a word.
- **They can throw our work away.** When the two sides conflict, `gh repo sync` refuses unless it is given `--force`, and with `--force` "the two branches will be synced using a hard reset": the branch (`dev` or `main`) becomes Servo's `main`, and our commits are gone from it.[25]
- **They do not move `servo-upstream`,** so the record of what we have merged would be wrong.

Safeguards:

- The rule above, repeated in `CONTRIBUTING.md` (follow-up for #1's files).
- For #4: protect `dev` and `main` so that changes arrive only through pull requests, and switch on "Do not allow bypassing the above settings", so that the rule binds the owner's account too.[17] A sync then has nothing it is allowed to write. This is taken from GitHub's documentation and was not tested for this record; #4 should try the button once the protection is in place.
- If it happens anyway: `dev` or `main` is put back with a forced push to the last good commit, which only the orchestrator may do, in a turn the owner starts.

### Paths that are always ours

A few paths exist in both projects but mean something different in each. For these, the result of every merge is our version, whatever Servo did:

```text
.github
README.md
CONTRIBUTING.md
CODE_OF_CONDUCT.md
SECURITY.md
PULL_REQUEST_TEMPLATE.md
```

Servo's versions would mislead or act on our repository: its `SECURITY.md` sends vulnerability reports to Servo, its code of conduct names Servo's contacts, and `.github/` is covered in [section 6](#6-servos-workflows-settings-files-and-tooling). The four community files were replaced by #9. Removing `.github/` and `PULL_REQUEST_TEMPLATE.md` is the first work of #3.

The list is short on purpose. Every other file of Servo's stays where it is, including files we do not use, because deleting or moving a Servo file turns each later upstream change to it into a conflict.

`LICENSE` is not on the list. It is Servo's file, the Mozilla Public License 2.0, and we leave it untouched, so it never conflicts.

## 4. Telling our changes apart

**Decision.** Git is the record of what we changed. There are three kinds of file, and each can be recognised without a list kept by hand.

| Kind of file | How to recognise it | Header |
| --- | --- | --- |
| Ours | Under `preck/`, under `docs/decisions/`, under `docs/measurements/`, or one of the paths in the list above, plus the few root files we add (`ROADMAP.md`) | The Preck.Dev copyright notice and the MPL 2.0 notice, as `CONTRIBUTING.md` sets out |
| Servo's, unchanged | Identical on `servo-upstream` and `dev` | Servo's, untouched |
| Servo's, changed by us | Differs between `servo-upstream` and `dev` | Servo's, untouched |

To see the changes, in a clone that has fetched from `origin`:

```sh
# Every file of Servo's that we changed, and every file we added
git diff --stat origin/servo-upstream...origin/dev

# What we changed in one file or directory
git diff origin/servo-upstream...origin/dev -- components/script

# Our commits that touched it
git log --no-merges origin/servo-upstream..origin/dev -- components/script

# Our commits, one line per change, with the monthly merges
git log --oneline --first-parent origin/servo-upstream..origin/dev
```

On GitHub the same comparison is at `https://github.com/Preckster/project-sisu/compare/servo-upstream...dev`, within the display limits in section 1. It works once #3 has published the branch.

Rules that keep this readable:

- **Do not touch Servo's headers.** The licence forbids removing or altering its notices.[7] We add no notice of our own to a Servo file we change; the commit records who changed what. This is our reading of the licence and not legal advice: its section 3 requires that modifications are published under the same licence, which a public repository does, and does not ask for a description of each change.[7][27]
- **Our new files carry our header.** The licence allows adding accurate copyright notices.[7] Servo's licence check (`./mach test-tidy`) accepts the header from `CONTRIBUTING.md`; this was tested against the check's code.[28][29]
- **Prefer a new file to an edit.** Code of ours goes in `preck/` or in a new file where possible. Edits to Servo's files are kept small.
- **No reformatting, renaming or moving of Servo's files** unless the change needs it. Each one becomes a conflict at the next merge and noise in the comparison.
- **Delete, do not comment out,** when a part of Servo is replaced.
- **No marker comments** such as `// PRECK:` around changed lines. They go stale, and `git blame` already answers the question.

## 5. Layout

**Decision.** Servo's tree stays at the repository root with its own layout (`components/`, `ports/`, `python/`, `resources/`, `support/`, `tests/` and so on). Everything we write that is not a change to Servo lives in one new top-level directory:

```text
preck/
  shell/      the browser's interface (Iced)
  headless/   the headless program and library
  cdp/        the Chrome DevTools Protocol server
  mcp/        the Model Context Protocol server
```

- **One directory, named after the owner.** A reader sees at once what is ours, and Servo will never create a directory of that name. The product has no name yet, and the codename must not be used for directories, crates or packages.
- **Package names:** `preck-shell`, `preck-headless`, `preck-cdp`, `preck-mcp`, until the product is named. This is a working convention; renaming a package is cheap.
- **One Cargo workspace.** Our crates join Servo's workspace through one added line, `"preck/*"`, in the `members` list of the root `Cargo.toml`.[20] The pull request that adds the first crate adds the line. They depend on Servo's crates the way `ports/servoshell` does, through the entries the root `Cargo.toml` already defines: `servo = { workspace = true }`.[20] A single workspace gives one `Cargo.lock` and one set of `[patch]` and `[profile]` sections, which Cargo reads only from the workspace root.[30]
- **Documentation.** Our documents go in `docs/decisions/` and, from #3, `docs/building.md`. Servo's own files in `docs/` stay.
- **servoshell stays** at `ports/servoshell` as Servo ships it.

The fork changes nothing in this section.

## 6. Servo's workflows, settings files and tooling

The rule: a file of Servo's is removed only if it would act on our repository or mislead a reader. Everything else is kept unchanged, used or not.

### Do workflows run on the fork? Yes: treat them as active

At the baseline `.github/` held 41 files: 28 workflows, 5 shared actions, and settings files.[31] They came with the fork. This record first said that none of them could run until the owner enabled workflows in the Actions tab. That was wrong, and nothing in this record depends on it any more.

**What was observed.** All times are UTC on 9 December 2026, read from `gh api repos/Preckster/project-sisu/actions/runs` and from the repository's activity.

- *Until 15:27, no run.* Events that Servo's `main.yml` is written to run on had already happened: pull requests #9, #10, #13 and #14 were opened, and #9 and #10 were merged into `main` (the last at 15:18:39).[32] Nothing was listed for any of them.
- *From 15:28, four runs of Servo's workflows.* Three ended as `startup_failure`, with no jobs, and one was skipped. The run ids, in the order of the table, are 48336669323, 48336743858, 48336743756 and 48336749318.

  | Started | Workflow | Event | Cause | Result |
  | --- | --- | --- | --- | --- |
  | 15:28:08 | `WPT Export` | `pull_request_target` | pull request #15 opened | `startup_failure` |
  | 15:28:29 | `Main` | `push` | the merge of #14 into `main` | `startup_failure` |
  | 15:28:29 | `Book Export` | `push` | the same push | skipped |
  | 15:28:30 | `WPT Export` | `pull_request_target` | pull request #14 closed by its merge | `startup_failure` |

- *So the change came between 15:26:17 and 15:27:58.* The opening of #14 at 15:26:17 started nothing; the opening of #15 at 15:27:58 started a run ten seconds later. This is read from the absence of runs, and no event of ours marks the moment.
- *Since #15 was merged (15:31:57), every run is ours.* `gh api repos/Preckster/project-sisu/actions/runs --paginate --jq '.workflow_runs[] | select(.created_at > "2026-12-09T15:31:57Z") | .path' | sort -u` lists only `dependencies.yml`, `sign-off.yml` and `style.yml`, the three workflows of #17, which ran on pull requests. No step was taken to enable them.
- *The settings show nothing that changed.* Read only: Actions is `enabled` and all actions are allowed (`actions/permissions`); the token is read-only by default and cannot approve pull requests (`actions/permissions/workflow`); approval for fork pull requests is `first_time_contributors`; there are no Actions policies (`actions/policies` lists none) and no self-hosted runners. The earlier version of this record already read `enabled` for the first of these and said it did not show the gate. None of these answers records when a setting was changed.

**What GitHub documents.** For forks, two statements: "Workflows don't run in forked repositories by default. You must enable GitHub Actions in the **Actions** tab of the forked repository."[10] and "When a public repository is forked, scheduled workflows are disabled by default."[11] The first stands in the sections on pull request events, under the heading "Workflows in forked repositories". On the other side, the page on a repository's Actions settings says: "By default, GitHub Actions is enabled on all repositories and organizations."[47] It describes approval of workflows from fork pull requests and a separate setting for forks of private repositories, and no step for enabling workflows in a public fork. The page on events says a `push` trigger "includes workflows that are not merged into the default branch".[10] No page that was read gives a date or a reason for the change at 15:28.

**Cause not established.** The documentation and the read-only checks above do not explain why workflows started to run at about 15:28. Nobody is known to have enabled them. No further guess is recorded here. What was not looked at: the Actions tab and the settings pages on the website, which need the owner's account.

**The rule.** Workflows on this fork are treated as active. Nothing in the repository, the process or the tickets may rely on the gate in the first quotation, and no ticket asks the owner to enable workflows. A change in either direction (workflows that stop running, or a setting that someone finds changed) is reported to the owner, since the cause of the first change is unknown.

**`pull_request_target` is blocked by default, and ours never use it.** GitHub added a default event policy that blocks `pull_request_target` in public repositories that have no applicable policy of their own, to be enforced from 2 December 2026.[48][49][50] This repository is public and has no Actions policy. Both `WPT Export` runs used that trigger and ended in `startup_failure`, so the block may explain them. That is not established: the runs say nothing about why they failed, and the page says enforcement from 2 December applies to repositories "that were using the default `pull_request_target` policy before general availability" without saying whether a repository created on 9 December is one of them.[48] It does not explain the `Main` run, which was a `push`. Our own workflows use `pull_request` and `push` and never `pull_request_target`; the three in #17 contain no mention of it when this was written. That stays the rule: a workflow of ours with `pull_request_target` needs the owner's decision first, and an event policy that allows it.[48]

If Servo's workflows had stayed in `main`, `main.yml` would run on every pull request and on every push to `main`; it has no check for which repository it is in. Four more workflows run on pull requests, and two on `pull_request_target`.[22] The three scheduled workflows run only from the default branch,[10] and neither `dev` nor `main` has any of Servo's now.

### What must be true before #4 adds our workflows

In this order, where the order matters:

1. **Servo's `.github/` is gone from `main`.** Done: #3's removal was merged as #15 at 15:31:57 UTC on 9 December. Check: `git ls-tree -r --name-only origin/main -- .github` prints nothing, until our own workflows are added.
2. **Nothing of Servo's has run since.** Check: the `gh api … --jq '.path' | sort -u` command above lists only files of ours.
3. **There is nothing to enable.** Our workflows run as soon as a trigger reaches a file of ours, as those of #17 did on pull requests. No ticket asks the owner to enable workflows in the Actions tab, and nothing waits for it.
4. **The workflow token stays read-only by default** (it is today), and each of our workflows asks for the permissions it needs.
5. **A scheduled workflow of ours is checked on the first day.** GitHub documents that scheduled workflows start disabled in a fork of a public repository,[11] and the documented gate for other triggers did not hold here, so whether this one holds is unknown. Scheduled workflows run only from the default branch.[10] Check that the workflow is listed as active and that its first scheduled run appears.
6. **Our workflows live only on `dev` and `main` and on branches cut from them.** `servo-upstream` holds Servo's workflows in its tree by design; step 3 of [A later upstream merge](#a-later-upstream-merge) checks, before each push, that none of them would run for that branch, and step 4 checks afterwards that none did.
7. **Branch protection** as set out in sections 1 and 3 and in [0002](0002-dev-and-main.md): merge commits allowed; "Require linear history" and "Require signed commits" off on `dev` and `main`; changes to `dev` and `main` only through pull requests, with no bypass, and only merge commits into `main`; `servo-upstream` protected against forced pushes and deletion.
8. **The workflows are written to run on Gitea runners too,** since builds move there when free usage ends.

### Dropped: all of `.github/` and the pull request template

All 41 files and `PULL_REQUEST_TEMPLATE.md` are removed by #3 and stay removed at every merge. They remain readable on `servo-upstream`. Servo's workflows have already started four times on this fork (above), so the removal could not wait. All of the files describe Servo's process, not ours, and some of them would act on our repository.

| What | State on our fork today | Why it cannot stay |
| --- | --- | --- |
| Workflows | Four runs on 9 December, before the removal (see above) | Left in `main`, they would run on our pull requests and pushes, with nothing to stop them. The build workflows pick a runner through `servo/ci-runners` and expect Servo's secrets for uploads, benchmarks and coverage.[22][33] |
| `CODEOWNERS` | Ignored: GitHub's API reports 32 "Unknown owner" errors for the file, because nobody it names has write access here. Code owners are asked for review only if they have write access to the fork.[34] | It names Servo's maintainers as responsible for our code. |
| `FUNDING.yml` | GitHub has read it: the API lists Servo's two funding links for our repository. No sponsor button is shown, because the button has to be enabled in the settings.[35] | Enabling the button would put Servo's funding links on our repository. |
| `dependabot.yml` | Documented as not active: on a fork, Dependabot's version updates must be enabled separately.[36] That was not tested here, and the documented gate for workflows did not hold (section 6). | Enabling Dependabot later would apply Servo's settings. |
| Issue templates and `PULL_REQUEST_TEMPLATE.md` | Active: the API lists Servo's three issue templates ("Bug Report", "Feature Request", "Roadmap Issue") and its pull request template as ours.[37] | They are written for Servo's process, and anyone opening an issue here today is offered them. |
| `codecov.yml`, `release.yml` | No effect today | Settings for Servo's coverage service and release notes. |

The Gitea mirror is a second reason. Gitea runs workflows from `.github/workflows` when a repository has no `.gitea/workflows`.[38][39] The mirror is not a fork, so nothing holds them back there.

Servo's bots and services do not follow us: the WPT sync bot, the Dependabot auto-merge, the benchmark and coverage services, and the label-driven test runs. Web Platform Tests updates reach us through the monthly merge.

### Kept unchanged

- **`mach`** and `python/`: `./mach bootstrap`, `build`, `run`, `test-unit`, `test-wpt`, `fmt`, `clippy` and `test-tidy`. Servo is built with `mach`,[40] and its contributors run `./mach fmt` and `./mach test-tidy` before each pull request.[41]
- **Tool settings:** `rust-toolchain.toml`, `rustfmt.toml`, `taplo.toml`, `.cargo/config.toml`, `.config/nextest.toml`.
- **`tests/`**, with Servo's expected results for Web Platform Tests.
- **`support/`, `etc/`, `.devcontainer/`, `shell.nix`, `.vscode/`**, including the parts for platforms that come later.
- **`mach` commands that act on Servo's services** (`try`, `upload-nightly`, `release`) stay in the tree and are simply not used.

### Changed, in ordinary pull requests

| File | Change | When |
| --- | --- | --- |
| `Cargo.toml` | The `"preck/*"` line; later, the dependency swaps | With the first crate |
| `servo-tidy.toml` | The `disallowed-coauthors` list is Servo's contribution policy.[42] Ours is `CONTRIBUTING.md`, which has no such rule, so the list is emptied. The check reads the whole commit history.[28] | #4 |
| `deny.toml` | Servo's list of accepted licences is the starting point for our licence check; entries are added as our own dependencies need them.[43] | #4 and later |
| `etc/about.hbs` | The template of the licence page. Its opening paragraph is ours: it says who makes a build available and where its source is. The rest of the file, with the FreeType entry and the list of licences, stays Servo's and takes Servo's changes. Step 7 of [A later upstream merge](#a-later-upstream-merge) checks that a merge has kept the paragraph | #188 |

### What our checks are built from (for #4)

Our workflows are new files in `.github/workflows/`. They call the same commands Servo's workflows call:[22][33]

| Check | Command |
| --- | --- |
| Build | `./mach build` |
| Tests | `./mach test-unit` |
| Style | `./mach clippy` and `./mach test-tidy` |
| Dependencies and licences | `./mach test-tidy`, which runs `cargo-deny` with `deny.toml`[28][43] |

Standard GitHub-hosted runners are free for public repositories.[44] These commands were read from Servo's workflows, not run for this record; the host used has no Rust toolchain. Running them is the baseline build in #3.

## 7. The rule for pull requests

This is the whole rule. Every ticket can copy it as it stands.

> **Every pull request is opened in `preck-dev/project-sisu`. None is ever opened in `servo/servo`.**
>
> 1. Once in every clone, before any other `gh` command: `gh repo set-default preck-dev/project-sisu`
> 2. Open the pull request with the repository, the base and the head all named: `gh pr create --repo preck-dev/project-sisu --base dev --head <branch> --title "<title>" --body-file <file>`
> 3. Read the address that `gh` prints. It must start with `https://github.com/preck-dev/project-sisu/pull/`.
> 4. Every other `gh` command that reads or changes a pull request or an issue carries `--repo preck-dev/project-sisu` as well (`gh pr view`, `gh pr merge`, `gh pr close`, `gh issue comment` and the rest).
> 5. On the website, open a pull request only from `https://github.com/preck-dev/project-sisu/compare/dev...<branch>?expand=1`, and check that the page names `preck-dev/project-sisu` as the base repository before pressing the button. Do not use the "Contribute" button or the "Compare & pull request" banner.
> 6. If a pull request is opened in `servo/servo` by mistake, close it at once with `gh pr close <number> --repo servo/servo --comment "Opened by mistake; please ignore."` and say so in the handoff.

Why each step is there:

- **Step 1** writes `remote.origin.gh-resolved = base` into the clone's Git settings.[5] Without it, and with the `upstream` remote present, `gh` 2.46.0 chose `servo/servo` when run without a terminal, which is how every worker runs it. The setting belongs to one clone and is not copied by `git clone`, so every new clone needs it. The command can also fail without stopping a script; `gh repo set-default --view` shows whether it took.
- **Step 2** does not depend on step 1 having been done. `--repo` chooses the repository whatever the clone's settings say,[45] and `--head` stops `gh` from offering to push the branch somewhere or to create a fork of its own.[45]
- **Step 3** is the check that costs nothing and catches everything.
- **Step 5** is needed because the website sends a fork's comparisons to the parent, as section 0 shows.

A reviewer confirms that nothing went astray with `gh pr list --repo servo/servo --author Preckster --state all`, which must print nothing.

Two habits in the command blocks below serve the same end. Branches are cut with `git switch --no-track -c <branch> origin/dev`, so that a bare `git push` can never be aimed at `dev`. And the `upstream` remote has its push address disabled.

## Commands

Every block below was run, except for the corrections of 9 December (#19): see [What was run to check this record](#what-was-run-to-check-this-record), which says how, what was changed for the runs, and what was added since.

### Setting up a clone

```sh
git clone --filter=blob:none https://github.com/preck-dev/project-sisu.git
cd project-sisu
gh repo set-default preck-dev/project-sisu
gh repo set-default --view    # must print: preck-dev/project-sisu

# Servo as the remote `upstream`: its main branch only, no tags, and no pushing.
git remote add upstream https://github.com/servo/servo.git
git config remote.upstream.fetch '+refs/heads/main:refs/remotes/upstream/main'
git config remote.upstream.tagOpt --no-tags
git config remote.upstream.pushurl DISABLED
git fetch upstream
gh repo set-default --view    # must still print: preck-dev/project-sisu
```

A ticket that never touches Servo's side needs only the first four lines.

### First steps for #3

There is no import: Servo's source and history are already in `main`. #3 starts with two things, in a clone set up as above.

**This block is history.** It is kept as it stood when #3 was done, and it is not to be run again. Its step 2 and the stop rule below it (stop if the run count is not `0`) rested on the belief that workflows could not run on this fork until the owner enabled them. That belief was wrong ([section 6](#do-workflows-run-on-the-fork-yes-treat-them-as-active)): workflows started to run at about 15:28 UTC on 9 December, as #3's pull request (#15) was being opened, and a count other than `0` is now normal. What the block did is not rewritten: the branch `servo-upstream` was published and #15 removed Servo's `.github/`.

```sh
cd project-sisu
git fetch origin
git fetch upstream

# 1. Check the baseline: main and Servo must part at exactly this commit.
BASE=5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6
test "$(git merge-base origin/main upstream/main)" = "$BASE" && echo "baseline confirmed"

# 2. No workflow has ever run in our repository. Must print: 0
gh api repos/Preckster/project-sisu/actions/runs --jq .total_count

# 3. Publish pristine Servo at the baseline as the branch `servo-upstream`.
#    GitHub already has every object, so this sends none.
git push origin "$BASE:refs/heads/servo-upstream"

# 4. Remove Servo's .github directory and pull request template, on a branch cut from main.
git switch --no-track -c chore/remove-servo-github origin/main
git rm -r -q .github PULL_REQUEST_TEMPLATE.md
git commit -s -m "Remove Servo's .github directory and pull request template" \
    -m "They are written for servo/servo. See docs/decisions/0001-servo-fork-layout.md, section 6."

# 5. Check the result.
git diff --shortstat origin/main HEAD                    # 42 files changed, deletions only
git diff --name-status origin/main HEAD | grep -v '^D'   # must print nothing
git ls-files .github PULL_REQUEST_TEMPLATE.md            # must print nothing
git status --short                                       # must print nothing

# 6. Push the branch and open the pull request in our repository (section 7).
git push -u origin chore/remove-servo-github
gh pr create --repo Preckster/project-sisu --base main --head chore/remove-servo-github \
    --title "Remove Servo's .github directory and pull request template" \
    --body "Part of #3. Follows docs/decisions/0001-servo-fork-layout.md, section 6."
```

If step 1 prints nothing, stop: either `main` has been synchronised with Servo by some other route, or this record is out of date. *(Superseded: the original rule went on, "If step 2 prints anything but `0`, stop and tell the owner; someone has enabled workflows." It no longer applies; see above.)*

This pull request is an ordinary one and is squashed when merged. After it, #3 goes on to the baseline build and `docs/building.md`, as its issue says. The build is made from `main` and compared with phase 0's figures for `0ed16f7`, with the 22 commits of section 2 in mind.

### A later upstream merge

In a clone set up as above. A clone made with `--filter=blob:none` is enough.

```sh
cd project-sisu
git fetch origin
git fetch upstream

# 1. Choose the target ("How often"): the newest commit of Servo's main that is at least a day
#    old and whose own checks passed. The checks are the job `Result` of Servo's main workflow;
#    look at the failed jobs beside it too, and at the ones that have not finished.
git log upstream/main --first-parent --before='1 day ago' --format='%H %cI %s' -5
NEW=<full id of that commit>
gh api "repos/servo/servo/commits/$NEW/check-runs?check_name=Result" \
    --jq '.check_runs[] | "\(.status) \(.conclusion)"'    # must print nothing but: completed success
NAME=<its date, for example 2026-12-21; at a version bump the version, for example 0.10.0>

# 2. The pristine branch may only move forward, and dev must already hold all of it.
git merge-base --is-ancestor origin/servo-upstream "$NEW" && echo "moves forward"
git merge-base --is-ancestor origin/servo-upstream origin/dev && echo "dev holds the pristine branch"

# 3. Before the push: would anything of Servo's start? Workflows on this fork are active, so
#    this matters. Each `push:` must be followed by a `branches:` list, and no name in any
#    list may match `servo-upstream`.
git grep -n -A4 -E '^  push:' "$NEW" -- .github/workflows
#    Forms the line above cannot see. Must print nothing:
git grep -n -E '^on:.*(push|create|delete|workflow_run)|^  (create|delete|workflow_run):' "$NEW" -- .github/workflows
#    No run may exist for the branch yet. Must print: 0
gh api 'repos/preck-dev/project-sisu/actions/runs?branch=servo-upstream' --jq .total_count

# 4. Move the pristine branch forward, then check that nothing started (give GitHub a minute).
git push origin "$NEW:refs/heads/servo-upstream"
sleep 60
gh api 'repos/preck-dev/project-sisu/actions/runs?branch=servo-upstream' --jq .total_count   # must print: 0
gh api "repos/preck-dev/project-sisu/actions/runs?head_sha=$NEW" --jq .total_count           # must print: 0

# 5. Merge into a branch cut from dev. Git stops with conflicts wherever Servo changed
#    a file we removed or replaced. That is expected.
OURS=".github README.md CONTRIBUTING.md CODE_OF_CONDUCT.md SECURITY.md PULL_REQUEST_TEMPLATE.md"
git switch --no-track -c "upstream-merge/$NAME" origin/dev
git merge --no-ff --no-commit "$NEW"

# 6. Paths that are always ours: put back exactly what dev had, and drop the rest. The first
#    command lists the files that Servo brought to these paths; remove each by its name (a run
#    without a person refuses `git rm -r`). If it lists none, go on.
git diff --name-only --diff-filter=A HEAD -- $OURS
git rm -q -f <file> ...
git ls-tree -r -z --name-only HEAD -- $OURS | xargs -0 -r git checkout HEAD --
git diff --stat HEAD -- $OURS                # must print nothing

# 7. Resolve what is left by hand, `git add` each file, then build and test (docs/building.md).
#    The page census (docs/checks.md, "The page census") fails if Servo's tree of a page has
#    changed: read each changed line of docs/design/accessibility-page-content/census/expected-tree.txt, then
#    update the file with CENSUS_UPDATE=1; do not regenerate it unread.
#    Calls of content processes (issue #937; docs/design/process-lockdown-linux.md, section 2.8):
#    run the logging mode before and after the merge. etc/ci/lockdown_calls.sh is run as a job by
#    hand with two parts (docs/checks.md, "Jobs by hand"), once on dev before the merge and once on
#    the merged branch. Compare the tables, and explain in the pull request each call that is new
#    after the merge.
#    uv.lock stays ours, conflict or not: see "Python packages with known faults" below.
#    Run the test files that Servo adds once (issue #748), those in directories that
#    tests/wpt/include.ini skips too: a path named on the command line is run all the same, and
#    Servo has no expectation file for it. Look at each TIMEOUT and CRASH first; what Servo has
#    not built gets an expectation file with the reason. This lists the files that git added:
git diff --name-only --diff-filter=A HEAD -- tests/wpt/tests
git status
git diff --name-only --diff-filter=U    # must print nothing before the commit
#    The template of the licence page, etc/about.hbs, is Servo's file with one paragraph of ours:
#    its opening one, which says who makes a build available and where its source is (issue #188).
#    Take what Servo changed in the rest of the file, and keep our paragraph whatever Servo did
#    to its own. The first command must print 1, and the second must print nothing:
grep -c 'made available by Preck.Dev' etc/about.hbs
grep -n 'Servo Project</a>' etc/about.hbs

# 8. Commit and check.
git commit -s -m "Merge Servo at $(git rev-parse --short=7 "$NEW") (Servo $NAME)" \
    -m "Upstream: https://github.com/servo/servo/commit/$NEW"
git rev-list --parents -1 HEAD               # three ids: the merge, dev's tip, then the target
git diff --stat origin/dev HEAD -- $OURS     # must print nothing

# 9. Push the branch and open the pull request in our repository (section 7).
git push -u origin "upstream-merge/$NAME"
gh pr create --repo preck-dev/project-sisu --base dev --head "upstream-merge/$NAME" \
    --title "Merge Servo $NAME" \
    --body "Merges Servo up to $NEW. Conflicts and how each was resolved: <list them here>"
```

If step 3 shows a `push:` trigger with no `branches:` list, or a list that would match `servo-upstream`, or prints anything for the second command, or the run count is not `0`, stop before step 4. Workflows on the fork are active, so that workflow of Servo's would run in our repository each time the pristine branch moves. Raise it before going on. If a run is listed after step 4, do not delete it or re-run it: tell the owner, and read `event` and `path` of the run with `gh api repos/preck-dev/project-sisu/actions/runs/<id>`. At `5118b4a` the answer to all of this is that nothing starts; see [What a push of `servo-upstream` starts](#what-a-push-of-servo-upstream-starts).

Step 6 uses `git rm` and then `git checkout HEAD --`, where `git restore --source=HEAD` would look simpler.[46] In scratch runs `git restore` refused unmerged paths that our side had deleted, and stopped when a listed path did not exist.

Whoever merges the pull request uses `gh pr merge <number> --merge --repo preck-dev/project-sisu`, never `--squash` or `--rebase`. A reviewer checks it with the two commands at the end of step 8, and with `git merge-base --is-ancestor origin/servo-upstream upstream/main`, which succeeds only if `servo-upstream` holds nothing but Servo's commits.

### Python packages with known faults

Since 23 December 2026 ([#753](https://github.com/preck-dev/project-sisu/issues/753)) our `uv.lock`, the Python packages that `mach`, tidy and the Web Platform Tests run with, is newer than Servo's: Servo's versions have known faults. `uv.lock` and `[tool.uv]` in `pyproject.toml` are the whole difference. Servo's requirement files, those under `tests/wpt/tests` included, are not changed; where one of them pins a version with a fault, `override-dependencies` in `pyproject.toml` sets a floor in its place.

At every merge, whether Git reports a conflict or not, take our lock file and let `uv` add what Servo's requirement files now ask for. Run this in step 7, before `git add`:

```sh
git checkout HEAD -- uv.lock
uv lock          # changes only what the merged requirement files make it change
uv lock --check
```

Never take Servo's `uv.lock`: it would bring the old versions back without a word. An override also hides what Servo asks for. So compare each name in `override-dependencies` with Servo's requirement files: if Servo now wants a newer version, raise the floor to it; if every file of Servo's that names the package is at the floor or above, drop the override.

`pillow` 13.0.0 stays although GHSA-rr9w-vmjp-9cg9 names it: no release mends it yet, and the fault is in `ImageMath`'s divide and modulo, which nothing here calls.

`etc/ci/scenario/uv.lock` is left as Servo has it. No check of ours installs it, so its warnings are dismissed as not used. Raise it before anything of ours runs those scripts.

### A single fix between merges

```sh
git fetch upstream
git switch --no-track -c fix/servo-<short id> origin/dev
git cherry-pick -x -s <commit id on Servo's main>
```

This lands as an ordinary, squashed pull request, opened by the rule in section 7. `servo-upstream` does not move.

So a file that the fix adds counts as a file of ours in the `Style` check. Do not put our header on it: give it a line in `etc/ci/licence_header_exceptions.txt`, under "Files from other projects", that names Servo's commit. The next merge of Servo brings the file itself and takes the line out again; the check fails on a line that covers no file of ours.

### What the merge of 21 December 2026 taught

Written on 23 December 2026 ([#678](https://github.com/preck-dev/project-sisu/issues/678)), from the merge of `8750753` (#559, pull request 682). It adds to the steps above and changes none of them.

**1. Plan for the queue at GitHub.** The checks of pull request 682 were created at 03:42 UTC and the last of the six turned green at 07:17, three and a half hours later. No single job ran for more than 45 minutes; the rest was waiting for a runner. The summary checks wait too: `Clippy`, which takes three seconds, started 37 minutes after the job that it sums up. So:

- Run everything on our own build machines before the push, and push once. Each push starts the six checks again and goes to the back of the queue.
- Do not merge `dev` in only to be up to date. Do it for a conflict, or when something on `dev` is needed.
- Agree with the reviewer beforehand on what he runs himself, so that his runs and the checks go side by side.

**2. Green checks do not cover the merge with a `dev` that has moved.** GitHub tests a pull request merged with `dev` as it was at the push. Nothing runs again when `dev` moves (`strict_required_status_checks_policy` is off, [`checks.md`](../checks.md)), and switching that on would send a merge back into the queue at each landing. Between the last push of 682 and its landing, eight pull requests landed on `dev`. Git saw no conflict with any, though the two sides had changed nine files in common, among them the layout of flex rows (671 and Servo). So whoever lands the merge first does this, with the newest `dev`:

```sh
git fetch origin
git switch --no-track -c landing-check origin/dev      # a throwaway branch, never pushed
git merge --signoff --no-edit <reviewed head>          # a conflict: back to the author
git log --oneline <dev at the last push>..origin/dev   # what has landed since
# Files that both sides changed, and that no check has seen together:
comm -12 <(git diff --name-only <dev at the last push> origin/dev | sort) \
         <(git diff --name-only <dev at the last push>...<reviewed head> | sort)
cargo metadata --locked --format-version 1 > /dev/null  # the lock file still fits
```

- If the second list names Rust code, compile on both JavaScript engines and run the tests of that area. If it names only `Cargo.lock` and documents, `cargo metadata --locked` is enough.
- `dev` moves on during that too. Do it once, note on the ticket which commit of `dev` it was done with, and land. Do not start again for a landing that shares no file.
- Afterwards read the run on `dev`. The run of the merge commit itself may be cancelled because something landed right after it (this happened with `fad5513`); then the next run of `dev` that finishes is the one to read.

**3. Our other forks have to move along.** Servo moves the packages that we have forked. In step 7, compare each row with what Servo's `Cargo.toml` says at the target.

| Fork, and what `dev` pins | When a merge of Servo has to move it | How |
| --- | --- | --- |
| `Preckster/stylo`, branch `preck-main` (for [#664](https://github.com/preck-dev/project-sisu/issues/664): `-webkit-line-clamp`, which Stylo has for Gecko only) | **Each time that Servo changes the `rev` of Stylo**, which it did seven times between 9 and 18 December | See below |
| `Preckster/webrender`, branch `preck-0.70` ([`fonts-skrifa.md`](../design/fonts-skrifa.md)) | When Servo asks for another version of WebRender. A `[patch]` for a version that nobody asks for is ignored with only a warning, and FreeType would be back | A new branch from that release, each topic that is still needed applied again. A security fix of Mozilla's that no release has yet is a topic too: `git cherry-pick -x -s` from the branch `upstream` of `servo/webrender`, which follows Mozilla's source ([#923](https://github.com/preck-dev/project-sisu/issues/923)). Where that version stands on later work and conflicts, take the one of Mozilla's ESR branch (`gfx/wr` in `mozilla-firefox/firefox`), with its author, date and message, and name the commit ([#947](https://github.com/preck-dev/project-sisu/issues/947)) |
| `Preckster/ipc-channel`, branch `preck-0.23.1` ([0004](0004-windows-transport.md)) | When Servo asks for another version of `ipc-channel` | The same |
| `Preckster/rust-cssparser`, branch `preck-0.38` (for [#948](https://github.com/preck-dev/project-sisu/issues/948) and [#2505](https://github.com/preck-dev/project-sisu/issues/2505): cssparser 0.38.0 with two corrections that no release has yet) | When Servo or Stylo asks for another version of `cssparser`. As with WebRender, the `[patch]` is then ignored with only a warning | **Look first whether the release has Servo's commits `2436e4330d8f`** (the test `bad_url_escape_after_whitespace` in its `src/tests.rs`) **and `3a1d1c7a2980`** (no `CloseCurlyBracket` in `RuleBodyParser::next`, `src/rules_and_declarations.rs`). If it has both, the fork goes: take out the line in `Cargo.toml` and the one in `deny.toml`, and write the licence pages again. If not, a new branch from that release with the topics that it lacks applied again. The tests in `tests/unit/style/bad_url.rs` and `stray_brace.rs` stay in both cases and fail when a correction is lost |
| `Preckster/mozangle`, branch `preck-0.7.1` (for [#1579](https://github.com/preck-dev/project-sisu/issues/1579): a limit for the work of ANGLE's translator) | When Servo asks for another version of `mozangle`. The `[patch]` is then ignored with only a warning, but the build fails, because `MaxTranslationWork` is missing | A new branch from that release with the topics in its `PRECK.md` applied again. The tests `check_34_the_limit_for_the_work` and those of the fork stay |
| `Preckster/boa`, branch `preck-0.22` ([0003](0003-boa-and-wasmtime.md)) | Not by Servo's version of anything, but its ICU4X range has to hold what SpiderMonkey asks for (0003, section 1) | A topic in the fork, then the pin |

**Stylo is the one that cannot simply be merged.** Servo puts its changes on top of Mozilla's Stylo again about once a month, by a rebase, so the new `main` does not contain the old one. The revisions that Servo pinned on 9 and on 16 December show it: they part at a commit of 1 November, with 28 commits on one side and 122 on the other. So, before the merge, in the fork:

1. `git merge-base --is-ancestor <the rev that preck-main stands on> <Servo's new rev>`.
2. **If it succeeds** (Servo only added commits): merge the new `rev` into `preck-main` with a merge commit.
3. **If it fails** (Servo has rebased): cut a new branch from the new `rev`, named after Servo's date for it (`preck-2027-01-01`), and apply each topic that `PRECK.md` lists and that is still needed again with `git cherry-pick -x -s`. Never merge across a rebase: that brings the old copies of Servo's commits beside the new ones. The old branch stays, so that old commits of `dev` keep building.
4. A pull request in the fork, reviewed there. Then all entries of Stylo in our `Cargo.toml` (`selectors`, `servo_arc`, `stylo` and the five `stylo_*`) go to the one new commit of the fork, in the merge itself. One entry left at Servo's address gives two copies of the crate, and types that do not fit each other.
5. In `Cargo.lock`, no package may come from `servo/stylo` any more.

The fork's pull request needs a reviewer before the merge can be finished, so begin with it as soon as the target is chosen.

**4. A field that Servo adds can be a way round a gate, and still compile.** The rules for messages have no wildcard arm, so a new message does not compile. That did not hold for a new field in a request or an answer. Since #678 the gate of the network names every field of `RequestBuilder`, `RequestClient` and, for an opaque answer, `Metadata` ([`678-kept-answers-and-request-fields.md`](../design/process-broker/678-kept-answers-and-request-fields.md)). For the other types that cross between processes, read every field and type name that Servo added:

```sh
git diff <merge base> "$NEW" -- components/shared |
    grep -E '^\+pub type |^\+ +(pub(\([a-z]+\))? )?[a-z_]+: [A-Z][^=;]*,$'
```

Do not search for `Sender` and `Callback` only. Both ways round our gates that this month brought, the handle of a cache and the body of an opaque answer, are callbacks behind a name of their own (`CacheHandle`, `OpaqueResponseBody`).

### What the merge of 24 December 2026 taught

From the merge of `cb2a5f0` ([#678](https://github.com/preck-dev/project-sisu/issues/678), pull request 1264). The target was from the same day and not a day old, as "How often" asks; that was decided for this merge, and its `Result` had passed. The rule stays.

Each of these came from code that merged without a conflict, or compiled after one.

**1. A message can keep its name and change its meaning.** Servo's [`03a2bfd`](https://github.com/servo/servo/commit/03a2bfd81a36ad2441e15fc4179d7aa8cdf1db76) lets the constellation report the load status, and reports "started" when a navigation is asked for. Until then it was said when the new document came, and our window forgets what belongs to the old document at that moment: the answers about permissions, the watch of the position, the page for a failure, the count of blocked requests. In the merge "started" is again said when the document arrives; WebDriver is told at once, as in Servo. So for each message to the embedder that Servo sends from another place or at another time, read who listens to it in `preck/shell` and what each listener takes it to mean.

**2. When a gate begins to refuse a message, look for our own senders of it.** Two lines of ours still sent the load status from the page (#1112 and #826). They compile, and the gate would have refused them and counted an offence.

```sh
git grep -n '<name of the message>' -- components preck
```

**3. Both sides can add the same thing in the same week.** Servo and we both added a stop for a tab, with the same names. Git reports only some of the places: `script_thread.rs` had two functions `handle_stop` and no conflict. Take one side as a whole, keep the tests of both, and search for the name afterwards.

**4. A new loop over the pages in the constellation needs our two questions**: is the page of the same kind of session (private or not), and has its session ended? Servo has neither. The compiler finds only a changed key of a map.

**5. A new version of a library whose work we count is a new count.** The limit for SVG pictures (`components/net/svg_drawing.rs`) follows what `resvg` does. Compare the sources of the two releases, not only the names that no longer compile.

**6. A change that leans on SpiderMonkey can take a protection away on Boa, and git says nothing.** Servo's [`2dad846`](https://github.com/servo/servo/commit/2dad8461e4) no longer hides the error of another site's script itself; SpiderMonkey's report now says that it is muted. Boa has no such flag, so the merged code would have told the page the text and the place of the error. Only the Boa build noticed, because a field was missing. So check `servoshell` on Boa in the first job (the command is in `.github/workflows/clippy.yml`), and for each new field that comes from the engine ask what Boa puts there.

**7. The licence pages change with nearly every merge.** `python3 etc/ci/licence_pages.py write` belongs in the first job, together with the lock file, and the pages in the same push. The `Dependencies` check shows only the first lines of the difference. The versions of AWS-LC and SQLite are written by hand in `etc/about.hbs` and `docs/licences-native.md`, and no check compares them: look at the native crates (`*-sys`) in the lock file.

## What was run to check this record

The command blocks were taken out of this file by a script and run in scratch clones, in two set-ups. Nothing was pushed to GitHub in either; the list of branches on GitHub was read before and after each run and was the same.

- **Against the real fork.** A fresh clone of `https://github.com/Preckster/project-sisu.git`. The blocks ran as written with two changes: every `git push` became `git push --dry-run`, and the `gh pr create` command was left out.
- **Against a local stand-in for the fork.** An upstream merge cannot be tried on the real fork without pushing, and on 9 December Servo's `main` had not moved past the baseline, so there was nothing newer to merge. The stand-in is a local repository that Git was told to use in place of our address (`url.<base>.insteadOf`, for that process only). Its `main` held our commit from #9 replayed on `0ed16f7`, so that the 22 real Servo commits up to `5118b4a` were there to be merged. The blocks ran word for word, pushes included, with these changes: the baseline id in the block for #3 was replaced by the id of `0ed16f7`; the two placeholders `NEW` and `NAME` were filled in; and the `gh pr create` commands were left out. `upstream` was the real `servo/servo` throughout.

| Run | Result |
| --- | --- |
| **Setting up a clone**, real fork, as written | 77 s, 343 MiB. With both remotes present, `gh repo set-default --view`, `gh repo view` and `gh issue list` all chose `Preckster/project-sisu`. Only `upstream/main` was fetched, and no tags. A push to `upstream` was refused: `fatal: 'DISABLED' does not appear to be a git repository`. |
| **First steps for #3**, real fork, pushes as dry runs | Step 1 printed `baseline confirmed`; step 2 printed `0`. As dry runs, both pushes were reported as `[new branch]`, for `servo-upstream` and for the removal branch; a dry run sends nothing, so GitHub was not asked to accept them. The removal commit is signed and signed off and removes 42 files (4,598 lines) and nothing else. After it, the tree differs from Servo at the baseline in exactly this: the 41 files under `.github/` and `PULL_REQUEST_TEMPLATE.md` are gone, the four community files are ours, and `ROADMAP.md` and `docs/measurements/compatibility-target-sites.csv` are added. |
| The same two blocks, stand-in, word for word | The same results. `servo-upstream` and the removal branch arrived in the stand-in. The removal was then landed there as a squash merge. |
| **A single fix between merges**, stand-in | Servo's commit `8336433` (a WebGL fix, one file) was cherry-picked onto `main`. The commit is signed, signed off and carries the line `(cherry picked from commit …)`. It was landed as a squash merge. |
| **A later upstream merge**, stand-in, with `5118b4a` as the target, after scratch commits of ours had added a workflow, a crate under `preck/` and the `Cargo.toml` line | Worked, in 7 s, in a clone made with `--filter=blob:none`. Step 2 printed both confirmations. Step 3 listed six `push:` triggers, each with a `branches:` list naming only `main`, `try`, `release/**` or `gh-readonly-queue/**`. Git reported one conflict, a workflow that Servo had changed and we had removed, and step 6 resolved it. `Cargo.toml` merged by itself and kept our line. The file changed by the cherry-pick merged without a conflict and came out identical to Servo's. The result is a signed merge commit whose parents are `main`'s tip and the target; `.github/` held only our workflow, and the paths that are always ours were identical to `main`'s. |
| **Section 4's commands**, stand-in, after that merge was landed with a merge commit | They listed our four commits and the merge, and our changes: the community files, the two added files, the removed template, the `Cargo.toml` line, the crate, and `.github/` with Servo's 41 files gone and ours added. `servo-upstream` was an ancestor of both `main` and Servo's `main`. |
| `gh` in a clone with both remotes and no default set | Chose `servo/servo` for `gh repo view`, `gh issue list` and `gh pr list`. With `--repo`, or after `gh repo set-default`, it chose ours. In the stand-in, where `gh` could not see `origin` at all, `gh repo set-default` failed and `gh` again chose `servo/servo`: step 2 of the rule in section 7 must not rely on step 1. |
| The website, without signing in | `…/project-sisu/compare` and `…/project-sisu/compare/<branch>` redirect to a comparison against `servo:main`; the second lands on `github.com/servo/servo/compare/…`. `…/project-sisu/compare/main...<branch>` stays in our repository. |
| Every address in the list of sources | All 46 answered with status 200, and every quotation in this record was found word for word in the page it is attributed to. This was done for the first 46 addresses, before the correction of 9 December. |
| **The correction of 9 December (#19)**, read-only, real fork | Run list, settings, activity feed and the `on:` blocks of all 28 workflow files on `servo-upstream` read through `gh api` and `git grep`. Steps 3 and 4 of A later upstream merge were run as far as they can be without a push, with `5118b4a` as the target: the second `git grep` of step 3 printed nothing, its `gh api` command printed `0`, and the `head_sha` command of step 4 printed `0`. As controls, the same two query forms printed `2` for `branch=main` and for the full id of `c3d7023`. Sources [10], [11] and [47] to [50] were opened and read that day, and the quotations from them in sections 0 and 6 are word for word. [51] was read for its `branch` and `head_sha` parameters. |

Carried over from the first draft and not repeated, because the fork does not change them: the clone sizes and times in section 1; the four-part push; the test that a squashed upstream merge leaves Git counting every upstream commit as unmerged; and the test of our file header against Servo's licence check.

Not tested:

- The `./mach` commands. The host has no Rust toolchain; that is #3.
- A merge of a Servo commit newer than the baseline, on the real fork. None existed, and it would have needed a push.
- The check after a push (step 4 of A later upstream merge). No push of `servo-upstream` was made for the correction, so the two commands have only been run against the history that exists. The first push, at 15:25:23 UTC, is the one real case, and it came before the first run of any kind.
- The "Sync fork" button, the Actions tab and settings pages on the website (they need the owner's account), a temporary private fork, and detachment by GitHub Support. Each would have changed the real repository or needed the owner.
- How GitHub's pull request page copes with a monthly merge of about 490 commits. If the page fails, merge from the command line with `gh pr merge <number> --merge --repo Preckster/project-sisu`.

## Rejected options

**Move `main` back to `0ed16f7`.** See section 2.

**No `servo-upstream` branch; rely on GitHub's comparison with the parent.** See section 3. The comparison is kept as a convenience; the branch is kept as the record.

**Use "Sync fork" for the monthly merge.** See section 3.

**Keep `main` as pristine Servo and do our work on another default branch.** This is how a fork that sends its work back upstream is usually kept, and "Sync fork" would then be safe on `main`. Rejected because every issue, ticket and setting of ours already names `main` as the place our work lands; because a pristine `main` would hold Servo's workflows on the one branch name they are written to run on; and because people expect `main` to hold a project's own code. (Since [0002](0002-dev-and-main.md), our work lands on `dev`, the default branch, and `main` holds our releases. `main` is still not pristine Servo, and the reasons above still stand.)

**An ordinary repository that is not a GitHub fork.** This was the first draft's recommendation: a new SHA-1 repository, with Servo's history pushed to it in four parts. It avoids costs 1 to 8 of section 0. The owner decided for a fork, which needed no import and shows plainly where the code comes from. Section 0, cost 6, says what changing course later would take.

**Keep the earlier SHA-256 repository.** It could hold Servo only as snapshots without history, because Git cannot fetch or push between hash algorithms,[1] and converting Servo's history failed in a test on the submodule entries from 2012. Superseded by the fork.

**A squashed import.** Not possible in a fork, which shares the parent's history. It would also lose `git blame`, `git bisect` and cherry-picking across Servo's commits.

**Servo in a subdirectory (`servo/`), ours at the root.** Every upstream merge would need path rewriting, and `mach`, the Cargo workspace and the tool settings all expect to sit at the root. Our crates would need a second workspace with copies of Servo's `[patch]` and `[profile]` sections, which Cargo reads only from a workspace root.[30]

**Servo as a submodule or a Git dependency, in a second repository.** That suits an embedder that uses Servo unchanged. We change Servo's own files in most pull requests; with two repositories each such change would be split in two and reviewed in two places.

**Our crates inside `components/` and `ports/`.** It follows Servo's layout, but mixes our files with Servo's and invites a clash if Servo adds a directory of the same name.

**A patch queue on top of pristine Servo.** Patches are hard to review and to bisect, and replacing the JavaScript engine is far too large a change to carry as patches.

**Keeping Servo's workflows and leaving them switched off.** This was first rejected on the belief that on a fork they are off already; they are not (section 6), and they started on 9 December. Each one can also be disabled in GitHub's settings. Neither that nor any other setting is part of the repository, so it would not reach the Gitea mirror or anyone's fork of ours. Each workflow Servo adds later would need the same treatment, and one forgotten workflow would run on its triggers like any other.

**Merging weekly, or from the release tag.** Weekly merges make four times as many merge pull requests, each of which needs the full build and tests, and they no longer match Servo's release notes. Tags are not on `main`. If monthly conflicts become too large to resolve in one piece, this is the first thing to revisit.

## Consequences for other issues

- **Owner:** there is nothing to enable: workflows on this fork are active, and Servo's were removed from `main` by #15 (section 6). If you know what changed at about 15:28 UTC on 9 December, or can see it in the Actions tab or the settings, say so; the record says "cause not established". Never press "Sync fork" (section 3). The earlier repository, `Preckster/project-sisu-sha256`, can be deleted.
- **#1:** done in #9. A follow-up should add to `CONTRIBUTING.md` the rule for pull requests from section 7 and the sentence that "Sync fork" is not used. An outside contributor's fork of our repository is also part of Servo's network, so the same care applies to them.
- **#3:** its title no longer fits, since there is nothing to import. Follow **First steps for #3** above, then make the baseline build.
- **#4:** everything under "What must be true before #4 adds our workflows" in section 6. Let sign-off and signature checks look only at `servo-upstream..HEAD`, since 38,300 of Servo's commits carry no signature and only 12,820 carry a sign-off. Empty `disallowed-coauthors`. Try the "Sync fork" button once `main` is protected, to confirm that it is refused.
- **#8:** mirror every branch, `servo-upstream` included. That branch carries Servo's workflows in its tree, and Gitea reads `.github/workflows`; make sure the mirror runs nothing for it.
- **Every ticket that opens a pull request:** copy the rule from section 7. It names `--base dev`.
- **#25:** see [0002](0002-dev-and-main.md). Pull requests and the monthly Servo merge land on `dev`; `main` moves at releases, by a pull request from `dev` merged with a merge commit.
- **Later:** put the two "always ours" commands in a script under `preck/` once the directory exists, and add a check that `servo-upstream` is an ancestor of Servo's `main`.

## Sources

- [1] https://docs.github.com/en/repositories/creating-and-managing-repositories/about-repositories — GitHub Docs: About repositories (About SHA-256 repositories)
- [2] https://docs.github.com/en/repositories/creating-and-managing-repositories/repository-limits — GitHub Docs: Repository limits
- [3] https://docs.github.com/en/get-started/using-git/troubleshooting-the-2-gb-push-limit — GitHub Docs: Troubleshooting the 2 GiB push limit
- [4] https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/proposing-changes-to-your-work-with-pull-requests/creating-a-pull-request-from-a-fork — GitHub Docs: Creating a pull request from a fork
- [5] https://cli.github.com/manual/gh_repo_set-default — GitHub CLI manual: gh repo set-default
- [6] https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/working-with-forks/about-forks — GitHub Docs: Forks
- [7] https://www.mozilla.org/en-US/MPL/2.0 — Mozilla Public License, version 2.0
- [8] https://docs.github.com/en/code-security/security-advisories/working-with-repository-security-advisories/collaborating-in-a-temporary-private-fork-to-resolve-a-repository-security-vulnerability — GitHub Docs: Collaborating in a temporary private fork to resolve a repository security vulnerability
- [9] https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/working-with-forks/syncing-a-fork — GitHub Docs: Syncing a fork
- [10] https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows — GitHub Docs: Events that trigger workflows (Workflows in forked repositories)
- [11] https://docs.github.com/en/actions/how-tos/manage-workflow-runs/disable-and-enable-workflows — GitHub Docs: Disabling and enabling a workflow
- [12] https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/working-with-forks/detaching-a-fork — GitHub Docs: Detaching a fork
- [13] https://docs.github.com/en/search-github/searching-on-github/searching-in-forks — GitHub Docs: Searching in forks
- [14] https://docs.github.com/en/account-and-profile/setting-up-and-managing-your-github-profile/managing-contribution-settings-on-your-profile/why-are-my-contributions-not-showing-up-on-my-profile — GitHub Docs: Why are my contributions not showing up on my profile?
- [15] https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets — GitHub Docs: About rulesets
- [16] https://docs.github.com/en/repositories/working-with-files/managing-large-files/about-large-files-on-github — GitHub Docs: About large files on GitHub
- [17] https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches — GitHub Docs: About protected branches
- [18] https://github.com/servo/servo/commit/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6 — Servo commit 5118b4a (9 December 2026), the baseline
- [19] https://github.com/servo/servo/commit/0ed16f769438fac66f276f63d91421e40c489c01 — Servo commit 0ed16f7 (8 December 2026), measured in phase 0
- [20] https://github.com/servo/servo/blob/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/Cargo.toml — Servo at 5118b4a: Cargo.toml
- [21] https://docs.github.com/en/pull-requests/committing-changes-to-your-project/viewing-and-comparing-commits/comparing-commits — GitHub Docs: Comparing commits
- [22] https://github.com/servo/servo/tree/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/.github/workflows — Servo at 5118b4a: .github/workflows
- [23] https://book.servo.org/for-maintainers/release-process.html — The Servo Book: Making a Release
- [24] https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/about-merge-methods-on-github — GitHub Docs: About merge methods on GitHub
- [25] https://cli.github.com/manual/gh_repo_sync — GitHub CLI manual: gh repo sync
- [26] https://docs.github.com/en/rest/branches/branches — GitHub Docs: REST API endpoints for branches (Sync a fork branch with the upstream repository)
- [27] https://www.mozilla.org/en-US/MPL/2.0/FAQ — MPL 2.0 FAQ
- [28] https://github.com/servo/servo/blob/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/python/tidy/tidy.py — Servo at 5118b4a: python/tidy/tidy.py
- [29] https://github.com/servo/servo/blob/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/python/tidy/licenseck.py — Servo at 5118b4a: python/tidy/licenseck.py
- [30] https://doc.rust-lang.org/cargo/reference/workspaces.html — The Cargo Book: Workspaces
- [31] https://github.com/servo/servo/tree/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/.github — Servo at 5118b4a: .github (CODEOWNERS, FUNDING.yml, dependabot.yml, issue templates)
- [32] https://github.com/servo/servo/blob/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/.github/workflows/main.yml — Servo at 5118b4a: .github/workflows/main.yml
- [33] https://github.com/servo/servo/blob/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/.github/workflows/lint.yml — Servo at 5118b4a: .github/workflows/lint.yml
- [34] https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/about-code-owners — GitHub Docs: About code owners
- [35] https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/displaying-a-sponsor-button-in-your-repository — GitHub Docs: Displaying a sponsor button in your repository
- [36] https://docs.github.com/en/code-security/dependabot/dependabot-version-updates/configuring-dependabot-version-updates — GitHub Docs: Configuring Dependabot version updates (Enabling version updates on forks)
- [37] https://docs.github.com/en/communities/using-templates-to-encourage-useful-issues-and-pull-requests/creating-a-pull-request-template-for-your-repository — GitHub Docs: Creating a pull request template for your repository
- [38] https://github.com/go-gitea/gitea/blob/main/modules/setting/actions.go — Gitea source: modules/setting/actions.go (default WORKFLOW_DIRS)
- [39] https://docs.gitea.com/administration/config-cheat-sheet — Gitea Docs: Configuration Cheat Sheet (WORKFLOW_DIRS)
- [40] https://book.servo.org/building/building.html — The Servo Book: Building
- [41] https://book.servo.org/contributing/making-a-pull-request.html — The Servo Book: Making a Pull Request
- [42] https://github.com/servo/servo/blob/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/servo-tidy.toml — Servo at 5118b4a: servo-tidy.toml
- [43] https://github.com/servo/servo/blob/5118b4ac84f2b5ffbfaf49cc4fe19bec5fc448b6/deny.toml — Servo at 5118b4a: deny.toml
- [44] https://docs.github.com/en/billing/concepts/product-billing/github-actions — GitHub Docs: GitHub Actions billing
- [45] https://cli.github.com/manual/gh_pr_create — GitHub CLI manual: gh pr create
- [46] https://git-scm.com/docs/git-restore — Git documentation: git-restore
- [47] https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/enabling-features-for-your-repository/managing-github-actions-settings-for-a-repository — GitHub Docs: Managing GitHub Actions settings for a repository
- [48] https://docs.github.com/actions/reference/security/securely-using-pull_request_target — GitHub Docs: Securely using pull_request_target (Default policy for pull_request_target)
- [49] https://docs.github.com/actions/how-tos/administer/control-workflow-execution — GitHub Docs: Governing execution of GitHub Actions workflows
- [50] https://github.blog/changelog/2026-12-02-github-actions-will-block-pull-request-target-by-default-in-affected-public-repo/ — GitHub Changelog, 2 December 2026: pull_request_target enforcement begins December 2
- [51] https://docs.github.com/en/rest/actions/workflow-runs — GitHub Docs: REST API endpoints for workflow runs (List workflow runs for a repository)
