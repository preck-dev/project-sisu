# Contributing

Thank you for wanting to help. Contributions are welcome. By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

Nothing of ours can be built or run yet (see the [README](README.md)): the source tree is still Servo's. For now the most useful contributions are to the plan and the documents. The plan is in [ROADMAP.md](ROADMAP.md).

## Reporting a security problem

Do not open a public issue. Follow [SECURITY.md](SECURITY.md).

## Proposing a change

1. **Start with an issue** for anything larger than a typo, so we can agree on the idea before you spend time on it.
2. **Fork** the repository and create a branch for your change.
3. **Keep the change focused.** One pull request should do one thing.
4. **Sign off every commit** (see below).
5. **Add the licence header** to every new file (see below). The `Style` check fails on a new file of ours without it.
6. **Open a pull request** against `dev` of `preck-dev/project-sisu`, following the rule in the next section, and explain what it changes and why. Link the issue it relates to.

Nothing lands on `dev` or `main` without a pull request. Every change is reviewed, and a pull request may be asked to change before it is merged.

Please write documents in British English ("licence", "colour") and in plain language.

## Branches and releases

- **`dev` is the default branch.** Every pull request targets it, and it is squash-merged there once its checks have passed. Branch from `origin/dev`. The ruleset of `dev` requires 16 checks: `Clippy`, `Dependencies`, `Sign-off`, `Style`, `Linux changed files`, `Linux part (build, smoke tests, window)`, `Linux part (engine tests)`, `Linux part (page tests)`, `Linux part (servoshell on Boa)`, `Linux part (unit tests)`, `Windows changed files`, `Windows part (browser window, UI Automation)`, `Windows part (build, smoke tests, crates)`, `Windows part (servoshell on Boa)`, `Windows part (unit tests)` and `Linux build-check pictures compared` ([what they do](docs/checks.md#the-checks)). The ruleset of `main` requires the first 15, without `Linux build-check pictures compared`: a release made from an older tag has no such job. A draft does not count as checked: its two `changed files` checks have other names.
- **`main` moves only when a release is cut.** It always holds a state that the project is willing to call a version. Nobody opens a pull request against it except for a release, and nobody commits to it directly.
- **A release is a pull request from `dev` into `main`, merged with a merge commit.** It comes from a branch `release/<version>`, which starts at one commit of `dev` and adds one commit with the number and the texts; afterwards `main` is merged back into `dev`. The maintainers open and merge it: `gh pr merge <number> --merge --repo preck-dev/project-sisu`. It is never squashed and never rebased. A squash or a rebase would give `main` new commits that `dev` does not have, and the next release pull request would then clash with them.
- **A fix that `main` needs between releases is made on `dev`** and goes out with the next release. It is not committed to `main`. A security fix that cannot wait for the rest of `dev` goes out in a release of its own, from a branch that starts at the last tag; afterwards `main` is merged back into `dev`. The steps are in [`docs/decisions/0002-dev-and-main.md`](docs/decisions/0002-dev-and-main.md#a-security-release-between-two-ordinary-ones).
- **The version that About shows is a number in the code, and the release pull request sets it (issue #472, W8).** It is the `version` in `preck/shell/Cargo.toml`, with its line in `Cargo.lock` and the line `preck-shell <version>` in `preck/shell/LICENCES.html`. **The number is raised before the release is merged into `main`, and so before the tag:** on the `release/<version>` branch, from which it reaches `dev` when `main` is merged back. All three are changed to the number of the tag (`python3 etc/ci/licence_pages.py check` fails when the page and the code disagree, and `python3 etc/ci/check_release_version.py <tag> preck/shell/Cargo.toml` when the tag and the code do; the release build runs that too and attaches nothing if it fails). Nothing else raises it, so between releases `dev` keeps the number of the last one. Only the release build shows the number alone: every other build adds its commit, for example `1.2.3 (abc1234def)`.
- **A published release gets its builds automatically (issue #234).** After the release pull request is merged and the tag is cut, publish the release on GitHub (`gh release create <tag> --repo preck-dev/project-sisu`, with the release notes); publishing starts the workflow `release-build.yml`, which builds the browser window for Windows from the tag and, after starting it once from the unzipped copy, attaches `shell-<version>-windows-x64.zip`, its `.sha256` file and the profile that the program was built with (`.profdata`, about 90 MB) to the release. The run takes about two hours once it has begun, with the job that tries a release build with content processes: do not announce the release before all three files are there (`gh release view <tag> --repo preck-dev/project-sisu`). The tag must hold the workflow, so cut it from `main` after the release pull request has brought it. **If the upload fails,** or the run is red, read the failed step in [the runs of the workflow](https://github.com/preck-dev/project-sisu/actions/workflows/release-build.yml); a download that failed is re-run with **Re-run failed jobs**, and the files can be made again by hand with `gh workflow run release-build.yml --repo preck-dev/project-sisu --ref dev -f tag=<tag>`. A tag that fails the licence check or does not start is not released: fix it on `dev` and cut the next version. What the workflow does, and the rules it keeps, are in [`docs/checks/releases.md`](docs/checks/releases.md#releases).
- **A release that publishes a build has a checklist (issue #192).** The build has to carry the licences of its parts and say where its source is, and the release note may claim no more than is true. The steps are in [`docs/releasing.md`](docs/releasing.md), each with the command or the file that shows it is done (for the blocker's lists, whose release check is not written, the test that will). Run the commands marked "before the tag" before the release pull request is merged, go through every step once the files are attached, and write what was found in a comment on the release pull request. Several steps cannot be ticked yet; the page says which, and what each waits for.
- **The merge of Servo** also lands on `dev`, through a pull request merged with a merge commit. One is due when 25 of Servo's commits wait (changed on 2 January 2027; before that, once a month).
- **`servo-upstream`** is unchanged: nobody commits to it and nobody opens a pull request against it.

The reasons are in the [decision record](docs/decisions/0002-dev-and-main.md).

## Merging a pull request into `dev`

This is for the maintainers who merge. A pull request into `dev` is squashed, and the message of the squash must keep the `Signed-off-by` line of every commit that was squashed, or the `Sign-off` check fails on the push to `dev` and, later, on the release pull request that carries the commit. `dev` cannot be rewritten, so a commit that lost its lines stays without them (issues #161 and #122: three did, and are listed in `etc/ci/sign-off-exceptions.txt`).

GitHub makes a description given with `--body` the whole message of the squash, and does not add the trailers of the commits to it. So do not give a description alone. Build the message from the description and the sign-offs, read it, and give it as a file:

```sh
n=<number of the pull request>
repo=preck-dev/project-sisu
msg="${TMPDIR:-/tmp}/squash-$n.txt"
body=$(gh api "repos/$repo/pulls/$n" --jq .body) &&
title=$(gh api "repos/$repo/pulls/$n" --jq '"\(.title) (#\(.number))"') &&
commits=$(gh api --paginate "repos/$repo/pulls/$n/commits" --jq '.[].commit.message') &&
signoffs=$(printf '%s\n' "$commits" \
  | grep -E '^Signed-off-by: .+ <[^<> ]+@[^<> ]+>[[:space:]]*$' | sort -u) &&
[ -n "$signoffs" ] &&
printf '%s\n\n%s\n' "$(printf '%s' "$body" | tr -d '\r')" "$signoffs" > "$msg" &&
cat "$msg" &&    # the description, then a blank line, then one line for each person who signed off
gh pr merge "$n" --squash --repo "$repo" --subject "$title" --body-file "$msg" \
  --author-email 6562599+Preckster@users.noreply.github.com ||
echo "STOPPED: nothing was merged (a call failed, or no Signed-off-by line was found). Run it again." >&2
```

Each step runs only if the one before it succeeded. If GitHub answers an error (a 503, for instance) to any of the three calls, or the commits hold no `Signed-off-by` line, nothing is merged and the last line says so. A merge that was refused by GitHub (a failed check, say) prints the same line after GitHub's own message. Do not work round it by merging with `--body` alone (pull request #197 was merged like that after a 503, and is listed in `etc/ci/sign-off-exceptions.txt`).

`--author-email` sets the email address that GitHub writes into the author field of the squashed commit. The address above is the no-reply address of the GitHub account that the maintainers merge from. Always give it, so that no personal address reaches the history: `dev` cannot be rewritten, and an address that has landed there stays.

Afterwards, check the commit that landed: `git fetch origin && git show -s --format=%B origin/dev` must end with the `Signed-off-by` lines, and the `Sign-off` run for the push to `dev` must pass. A release (a pull request into `main`) is merged with `--merge` and has no squash message to keep (see above). Why `Sign-off` does not read the co-authors of the squash instead is in [`docs/checks/sign-off.md`](docs/checks/sign-off.md).

## Where to open your pull request

This repository is a GitHub fork of Servo (`servo/servo`), and so is every fork of it that you make. GitHub treats all of them as one network, and both the `gh` command line and the GitHub website may aim your pull request at Servo's repository instead of ours. Servo is not expecting it and cannot use it.

**Every pull request is opened in `preck-dev/project-sisu`. None is ever opened in `servo/servo`.**

### With the `gh` command line

1. Once in every clone, before any other `gh` command, tell `gh` which repository is ours:

   ```
   gh repo set-default preck-dev/project-sisu
   gh repo set-default --view
   ```

   The second command must print `preck-dev/project-sisu`. If the first one says that the repository "does not correspond to any git remotes", your clone has no remote that points at ours (this happens if you cloned your own fork). Add one, then run both commands again: `git remote add project https://github.com/preck-dev/project-sisu.git`. The setting belongs to one clone, so repeat it in every new clone.
2. Open the pull request with the repository, the base and the head all named:

   ```
   gh pr create --repo preck-dev/project-sisu --base dev --head <your-branch>
   ```

   For a branch in your own fork, write `--head <your-user-name>:<your-branch>`.
3. Read the address that `gh` prints. It must start with `https://github.com/preck-dev/project-sisu/pull/`. If it does not, close the pull request at once (step 5) and start again.
4. Add `--repo preck-dev/project-sisu` to every other `gh` command that reads or changes a pull request or an issue, for example `gh pr view`, `gh pr close` and `gh issue comment`.
5. If a pull request is opened in `servo/servo` by mistake, close it at once with `gh pr close <number> --repo servo/servo --comment "Opened by mistake; please ignore."`, and tell us in the pull request or issue you meant to open.

### On the GitHub website

1. Open `https://github.com/preck-dev/project-sisu/compare/dev...<your-branch>?expand=1`. For a branch in your own fork, the address is `https://github.com/preck-dev/project-sisu/compare/dev...<your-user-name>:<your-branch>?expand=1`.
2. Before you press the button, check that the page names `preck-dev/project-sisu` as the base repository, with `dev` as the base branch.
3. Do not use the "Contribute" button or the "Compare & pull request" banner, and do not use an address that has only one branch in it, such as `…/compare/dev`. The decision record says not to use them, because on a fork GitHub may send them to a comparison on Servo's repository.

### What this was checked against

These points were checked on 9 December 2026 with GitHub CLI 2.46.0 and Git 2.47.3, using read-only commands only. The reasons are in sections 0 and 7 of the [decision record](docs/decisions/0001-servo-fork-layout.md).

- In a clone whose only remote was ours, `gh repo view` chose `Preckster/project-sisu`. With a second remote for Servo added, and no default set, `gh repo view`, `gh issue list` and `gh pr list` chose `servo/servo`.
- After `gh repo set-default Preckster/project-sisu`, the same clone chose our repository. The command failed, with the message above, where no remote pointed at ours.
- `https://github.com/Preckster/project-sisu/compare` redirects to `…/compare/servo:main...main`. `…/compare/<branch>` redirects to `https://github.com/servo/servo/compare/main...Preckster:project-sisu:<branch>`, a page on Servo's repository. `…/compare/main...<branch>` stays in our repository.

## Do not use "Sync fork"

GitHub puts a "Sync fork" button on the front page of a fork, and `gh repo sync` does the same from the command line. **Neither is used on this repository, on any branch, and nor is the matching call to the GitHub API (`merge-upstream`).** They write Servo's latest commits straight to a branch (`dev`, which is the default, or `main`) with no pull request, no review and no checks, and `gh repo sync --force` replaces that branch with Servo's and throws our commits away. Changes from Servo reach us once a month, in a pull request into `dev` that the maintainers prepare. If you think that `dev` is behind Servo, open an issue instead. The reasons are in [section 3 of the decision record](docs/decisions/0001-servo-fork-layout.md#sync-fork-is-never-used).

## Sign-off (Developer Certificate of Origin)

Every commit must carry a `Signed-off-by` line. It says that you have the right to submit the work under the project's licence, as set out in the Developer Certificate of Origin below. Add it with the `-s` option:

```
git commit -s -m "Describe the change"
```

This adds a line such as:

```
Signed-off-by: Your Name <your-email-address>
```

Use a name you are known by and an email address you control. A GitHub no-reply address is accepted. If you forget, you can fix the last commit with `git commit --amend -s`.

By contributing, you license your contribution under the Mozilla Public License 2.0, the licence of the project. The sign-off certifies that you have the right to do so.

```
Developer Certificate of Origin
Version 1.1

Copyright (C) 2004, 2006 The Linux Foundation and its contributors.

Everyone is permitted to copy and distribute verbatim copies of this
license document, but changing it is not allowed.


Developer's Certificate of Origin 1.1

By making a contribution to this project, I certify that:

(a) The contribution was created in whole or in part by me and I
    have the right to submit it under the open source license
    indicated in the file; or

(b) The contribution is based upon previous work that, to the best
    of my knowledge, is covered under an appropriate open source
    license and I have the right under that license to submit that
    work with modifications, whether created in whole or in part
    by me, under the same open source license (unless I am
    permitted to submit under a different license), as indicated
    in the file; or

(c) The contribution was provided directly to me by some other
    person who certified (a), (b) or (c) and I have not modified
    it.

(d) I understand and agree that this project and the contribution
    are public and that a record of the contribution (including all
    personal information I submit with it, including my sign-off) is
    maintained indefinitely and may be redistributed consistent with
    this project or the open source license(s) involved.
```

## Licence and file header

The project's own files are under the [Mozilla Public License 2.0](LICENSE). Every new file of ours carries the header below, with a Preck.Dev copyright notice. The licence forbids removing the notice. Which files are under which licence is in [docs/licences.md](docs/licences.md).

For source code, put this at the top of the file, using the comment style of the language (`//` for Rust):

```rust
// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
```

For other file types, use that file's comment style (`#` for shell, Python and TOML). Files of ours that cannot hold comments, such as data files, are covered by the notice in `docs/licences.md`. A file that comes from another project keeps its own licence and is listed there.

Servo's existing files keep the headers they already have. Do not change, replace or add to them, and do not put our header on a file that came from Servo. If you change a file that came from Servo, keep its existing header and notices as they are.

If a new file of ours takes code from one of Servo's files, say so in a line under the header, naming the file it came from. `components/fonts/platform/skrifa/font.rs` shows the form:

```rust
// Parts of this file are taken from Servo's components/fonts/platform/freetype/font.rs
// (the Servo Project Developers), under the same licence.
```

## Code and files from other projects

This section is about projects other than Servo. Code or a file copied from another project is accepted only if all of this holds:

- **Its licence is on our list.** The licence of that project is on the `allow` list in `deny.toml`. A data file that is not code (a list of towns, for example) may instead be under a licence that the team's legal counsel has checked for that file; its row in [docs/licences.md](docs/licences.md) names the check. Such a licence is not added to `deny.toml`, which is the list for packages.
- **It keeps its header.** The file keeps its original header and notices, and does not get ours.
- **It is listed.** The same pull request adds the file to the table in [docs/licences.md](docs/licences.md), with its origin and its licence.
- **A change to an Apache-licensed file is marked.** A file that was changed from an original under the Apache licence says in the file that it was changed.

A dependency is added as a crate, and not as a copy of its source.

## Contributions made with AI tools

Whoever signs off a commit answers for it, whatever tool wrote it. They have read it, and they have no reason to think that it reproduces someone else's code. The commits that the project's own agents make are signed off for the owner of the repository, who answers for them.
