<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Branch protection

These settings are written down here and applied by the owner or the orchestrator. The workers who wrote them cannot apply them.

Two branches are protected, and so is `servo-upstream`:

- **`dev`**, the default branch, where every pull request lands. It has the rules that `main` had before the two-branch flow (`docs/decisions/0002-dev-and-main.md`).
- **`main`**, which moves only at a release. It has the same rules, with two changes: only a merge commit can land a pull request on it, and it requires one check fewer.
- **`servo-upstream`**, unchanged since #4.

There are three rulesets: `29120974` (`dev: pull requests and checks`), `29118210` (`main: pull requests and checks`) and `29118211` (`servo-upstream: no force pushes, no deletion`). Read any of them with `gh api repos/preck-dev/project-sisu/rulesets/<id>`. The first requires the 16 checks of [The required checks](#the-required-checks) (since 31 December 2026), the second 15 of them (since 25 December 2026), each pinned to GitHub Actions (`integration_id: 15368`).

## Rulesets, not classic branch protection

GitHub has two ways to say the same thing: classic branch protection rules (`PUT /repos/{owner}/{repo}/branches/{branch}/protection`) and rulesets (`POST /repos/{owner}/{repo}/rulesets`).[2][3] We use **rulesets**, for these reasons:

- **"No bypass, administrators included" is a field you can read.** A ruleset has a list of actors who may bypass it, and `"bypass_actors": []` is an empty list, which anyone can check. Classic protection says it with `enforce_admins`, and the reading is less direct.
- **The merge methods are part of the rule.** The pull request rule names the methods allowed. Classic rules leave them to the repository's general settings. This matters here: `main` allows `merge` only, and `dev` allows more, though the repository's general settings are the same for both.
- **Opt-in rules.** In a ruleset, "Require linear history" and "Require signed commits" are rules of their own (`required_linear_history`, `required_signatures`). A ruleset that does not contain them leaves both off, and you can see that by reading it. Classic protection needs a separate call to turn signatures on or off.
- **One place to look.** `gh api repos/preck-dev/project-sisu/rules/branches/<branch>` lists every rule that applies to a branch, from whatever source.
- **GitHub's own direction.** Rulesets are where GitHub puts new rules.

Classic protection would do the job too. Its costs: no explicit empty bypass list, and the merge methods stay a repository-wide setting. Rulesets cost one more thing: `POST` creates a ruleset and never updates one, so do not run a `POST` twice. To change a ruleset, use `PUT` on its id with the whole body (the rules are replaced, not merged), as [the commands](#the-required-checks) do.[4]

Neither kind is read by Gitea. The mirror (#8) needs its own protection settings.

## Changing and reading the required checks

The commands that write the list of names into the two rulesets, and the way back, are in [The required checks](#the-required-checks). These only read:

```sh
gh api repos/preck-dev/project-sisu/rulesets/29120974 --jq '.rules[] | select(.type == "required_status_checks") | .parameters.required_status_checks[].context'
gh api repos/preck-dev/project-sisu/rulesets/29118210 --jq '.rules[] | select(.type == "required_status_checks") | .parameters.required_status_checks[].context'
gh api repos/preck-dev/project-sisu/rules/branches/dev --jq '.[].type'
gh api repos/preck-dev/project-sisu/rules/branches/main --jq '.[].type'
gh api repos/preck-dev/project-sisu/rulesets/29118210 --jq '.rules[] | select(.type == "pull_request") | .parameters.allowed_merge_methods'
```

The first should print the 16 names, the second the same without `Linux build-check pictures compared`. The third and fourth should each print `deletion`, `non_fast_forward`, `pull_request` and `required_status_checks` (in some order). The fifth should print `["merge"]`.

## What each setting does, and why

**`dev`** (the rules `main` had until the two-branch flow)

| Setting | Value | Why |
| --- | --- | --- |
| Changes only through pull requests (`pull_request`) | on, with 0 required approvals | `CONTRIBUTING.md`: "Nothing lands on `dev` or `main` without a pull request." Zero approvals, because GitHub does not let an author approve their own pull request, and today the pull requests are opened and merged from the owner's account. The review still happens, in the pull request, but GitHub does not count it. Raise the number when there is a second maintainer. |
| Required checks (`required_status_checks`) | the 16 names of [The required checks](#the-required-checks) | The point of [the checks](../checks.md#the-checks). A pull request cannot be merged until all of them have passed on its latest commit. |
| Checks pinned to GitHub Actions (`integration_id: 15368`) | on | Anyone with write access can set a commit status by hand. Pinning the source means only the real workflow's result counts. |
| Branch must be up to date (`strict_required_status_checks_policy`) | off | [Below](#why-a-branch-need-not-be-up-to-date). |
| No bypass (`bypass_actors: []`) | nobody | With an empty list, even the owner's account goes through a pull request. Note that an administrator can still edit the ruleset itself. |
| Force pushes blocked (`non_fast_forward`) | on | History on `dev` is shared, and the record's history is never rewritten. |
| Deletion blocked (`deletion`) | on | `dev` is the default branch and the repository would be left without one. |
| Merge commits allowed (`allowed_merge_methods` includes `merge`) | on | Every monthly merge of Servo lands on `dev` as a merge commit (decision record 0001, sections 3 and 4). Squash is how every other pull request lands. Rebase is left allowed, as it was on `main`; drop `rebase` from the list if you want GitHub to refuse it. The monthly merge pull request must still be merged with `--merge`, never `--squash` or `--rebase`. |
| Require linear history (`required_linear_history`) | **not in the ruleset, so off** | The rule forbids merge commits, so every monthly merge of Servo would be impossible. |
| Require signed commits (`required_signatures`) | **not in the ruleset, so off** | The rule checks every commit that a pull request brings in, not just the newest. Of the 59,811 commits Servo had when we forked, 38,300 are unsigned, and a monthly merge brings hundreds of Servo's commits, which we cannot sign. Our own commits are signed, and the `Sign-off` check covers exactly the commits that are ours. |

### Why a branch need not be up to date

With it on, every merge would force every other open pull request to be updated and to run all the checks again, which is about 18 to 24 minutes of waiting for the slowest of them.
The checks run again on `dev` after every merge (the `push` trigger), which finds a clash between two pull requests that were each green on their own.

**`main`** (the same rules, except for the two below)

| Setting | Value | Why |
| --- | --- | --- |
| Merge method (`allowed_merge_methods`) | `merge` only | A release is a pull request from `dev` into `main`, and it must be merged with a merge commit. A squash or a rebase would give `main` commits that `dev` does not have, and every later release would conflict with them (`docs/decisions/0002-dev-and-main.md`). With `merge` as the only method, GitHub refuses the other two for any pull request into `main`. |
| Required checks (`required_status_checks`) | the names of `dev` without `Linux build-check pictures compared`: 15 | A release made from an older tag has no job of that name, so the name would never report and the release could not be merged. |
| Everything else | as for `dev` | Pull requests only, the required checks pinned to GitHub Actions, no bypass, no force pushes, no deletion, and linear history and signed commits left off for the reasons above. Deletion is blocked because released history is permanent. |

The ruleset does not say that only `dev` may be the head of a pull request into `main`. Nothing in GitHub's rulesets can say it. It is a rule for the people who merge: a pull request into `main` is a release, and a release comes from `dev`.

**`servo-upstream`**

| Setting | Value | Why |
| --- | --- | --- |
| Force pushes blocked (`non_fast_forward`) | on | The branch only ever moves forward along Servo's `main` (decision record, section 3). A forced push would break the "this is pristine Servo" promise and `servo-upstream..dev`, on which the sign-off check relies. |
| Deletion blocked (`deletion`) | on | The branch is the record of the last Servo commit we merged. |
| Anything else | not set | In particular there is no pull request rule and no `update` rule. The branch is moved by an ordinary fast-forward push, directly, once a month: `git push origin "$NEW:refs/heads/servo-upstream"`. Those are not force pushes, so the ruleset lets them through. |

## Trying the rules

- **A required job that fails for a reason of the runner.** If GitHub changes the image of `ubuntu-24.04` or `windows-2022` and a job fails with no change of ours, the fix is a pull request that adapts the workflow. Until then, nothing can be merged. The break-glass step is the same `PUT` with the failing names taken out; say so in the pull request if it is used.
- A pull request into `main` that is not a release has no place in the two-branch flow: close it and open it again against `dev`.
- A release pull request offers "Create a merge commit" only, and `Sign-off` reads it differently from other pull requests ([Sign-off](sign-off.md)). The build jobs run on it too, since it is a pull request into `main`.
- The next monthly move of `servo-upstream` tries its ruleset. Before it, `git push origin servo-upstream:refs/heads/servo-upstream` (the branch pushed to itself, which changes nothing) must still be accepted.

## The required checks

**Why (issue #592).** Each build workflow used to end in a job of the workflow's name that waited for the parts and was the one required. It ran for some seconds, and stood at the end of the queue for a runner for 10 to 40 minutes. With the parts required by their own names, GitHub works out the result itself and no job waits for another. A commit status reported by the last part was not taken: it needs a right to write statuses in a job that runs the pull request's code.

These are the 16 names that the ruleset of `dev` requires. The ruleset of `main` requires 15: all but `Linux build-check pictures compared`, since a release made from an older tag has no such job. `etc/ci/check_checks_doc.py`, a step of `Style`, fails if this list and the names in the workflows differ.

- `Clippy`
- `Dependencies`
- `Sign-off`
- `Style`
- `Linux changed files`
- `Linux part (build, smoke tests, window)`
- `Linux part (engine tests)`
- `Linux part (page tests)`
- `Linux part (servoshell on Boa)`
- `Linux part (unit tests)`
- `Windows changed files`
- `Windows part (browser window, UI Automation)`
- `Windows part (build, smoke tests, crates)`
- `Windows part (servoshell on Boa)`
- `Windows part (unit tests)`
- `Linux build-check pictures compared`

**How they hold.**

- A job that GitHub skips counts as passed. So a part that the run does not want (documents only) passes under its own name, and the two `changed files` jobs must be required: without them, a first job that failed would skip every part and all of them would pass.
- A failed or cancelled job does not pass.
- In a draft the two `changed files` jobs have the names `... (draft)`, so the required name is missing until the whole run is there, although the parts that a short run leaves out show as skipped. For a moment after a pull request is marked ready, the new `changed files` job can have passed while GitHub has not yet made the checks of the parts and the skipped ones of the short run still stand. `Clippy`, which runs again too and takes minutes, is not green in that moment.
- Each of the two Linux parts that renders the build-check page hands on its pictures and then looks for the other's, and only the other's, so the later one compares them (issue [#2428](https://github.com/preck-dev/project-sisu/issues/2428)). GitHub may not hand out an upload of a moment ago (`No artifacts found for ID`), so a fetch that fails is tried again after 30 seconds and then counts as "not there yet", not as red.
- A part that compared says so in its output `compared`. When both parts passed and neither said it, the job `Linux build-check pictures compared` runs after them, fetches both and compares; it is red when the pictures differ or cannot be fetched. So no full run is green with nobody having compared, however close together the parts end. In every other run it is skipped and takes no runner, which counts as passed. `dev` requires it since 31 December 2026, so its red stops a merge there; the job appears only when both Linux builds have ended. `main` does not require it: there its red shows on the pull request but does not by itself stop a merge.

**Changing the rulesets**, for the owner or the orchestrator, when a name in the list changes. The new name has to be on `dev` with its job first, and `main` may require only names that every release has a job for: the block leaves `Linux build-check pictures compared` out for `main`. A pull request whose last run is older than the job can lack the name (a change of documents only, or a draft): close it and open it again. Run from the root of an up-to-date checkout of `dev`; the first block writes nothing to GitHub.

```sh
sed -n '/^## The required checks$/,/^## Sources$/p' docs/checks/branch-protection.md | sed -n 's/^- `\([^`]*\)`$/\1/p' |
  jq -R '{context: ., integration_id: 15368}' | jq -s . > checks.json
jq 'map(select(.context != "Linux build-check pictures compared"))' checks.json > checks-main.json
test "$(jq length checks.json) $(jq length checks-main.json)" = '16 15' || echo 'STOP: the list is not whole'
for pair in 29120974:checks.json 29118210:checks-main.json; do
  id=${pair%:*}
  gh api repos/preck-dev/project-sisu/rulesets/$id |
    jq '{name, target, enforcement, bypass_actors, conditions, rules}' > before-$id.json
  jq --slurpfile checks ${pair#*:} '(.rules[] | select(.type == "required_status_checks") | .parameters.required_status_checks) = $checks[0]' before-$id.json > after-$id.json
  diff before-$id.json after-$id.json
done
```

Read the two differences: only the list of names may differ. Then, in the same folder (running the block above again after this would overwrite the way back):

```sh
for id in 29120974 29118210; do
  gh api --method PUT repos/preck-dev/project-sisu/rulesets/$id --input after-$id.json
done
```

**The way back**, to the names before the change: `gh api --method PUT repos/preck-dev/project-sisu/rulesets/<id> --input before-<id>.json`, for both ids. A name in that list that no workflow makes any more never reports, and nothing could be merged.

## Sources

- GitHub's REST API description (the schema the bodies were compared with): https://github.com/github/rest-api-description/blob/main/descriptions/api.github.com/api.github.com.2022-11-28.json
- [2] GitHub Docs: REST API endpoints for rules, "Create a repository ruleset": https://docs.github.com/en/rest/repos/rules#create-a-repository-ruleset
- [3] GitHub Docs: Available rules for rulesets: https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets
- [4] GitHub Docs: REST API endpoints for rules, "Update a repository ruleset": https://docs.github.com/en/rest/repos/rules#update-a-repository-ruleset
- GitHub Docs: About rulesets: https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets
- GitHub Docs: REST API endpoints for protected branches (classic protection, for comparison): https://docs.github.com/en/rest/branches/branch-protection
- GitHub Docs: Secure use reference (pinning actions to a full commit, least-privilege tokens): https://docs.github.com/en/actions/reference/security/secure-use
