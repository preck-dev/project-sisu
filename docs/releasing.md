<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Releasing: the checklist for a release that publishes a build

A release that publishes a ready-to-run build hands people a program, and not only source. The program has to carry the licences of its parts and say where its source is, and what the release says of itself has to be true. This page is the list of steps for that, to be ticked for each release (issue #192, from the licence review, #173). Each step names the command or the file that shows it is done; steps 10 to 13, whose release check is not written yet, name the test of the specification that will show it.

How a release is cut and merged is in [`CONTRIBUTING.md`](../CONTRIBUTING.md#branches-and-releases). How its build is made and attached is in [checks/releases.md](checks/releases.md#releases). This page repeats neither.

- **Every release publishes a build.** Since issue #234, publishing a release starts the workflow that attaches the Windows zip of the browser window. A pre-release gets the zip in the same way (`v0.2.0-rc.1` did), so the list is gone through for a pre-release too.
- **The package** is what a person downloads: the zip, `shell-<version>-windows-x64.zip`, and the Linux archive, `shell-<version>-linux-x86_64.tar.gz` ([checks/releases.md](checks/releases.md#the-linux-archive)). The commands on this page are written for the zip. When a release has more than one package, each step is gone through for each of them.
- **Not every step can be ticked today.** Step 6 waits for texts that are not approved yet, step 7 for a reading that nobody has done yet, and steps 10 to 13 for the blocker's lists and their release check. [The table below](#what-cannot-be-ticked-today) says what each waits for. Until they can be ticked, no release passes this list.

## How to use it

1. **Before the release pull request is merged** (from `dev` into `main`): run the commands that the steps give for "before the tag". They read the tip of the release branch (`$release`, set below), which is what the tag will hold, so a fault is found before anything is public. Only step 16 reads `dev`. If the pull request is a draft, take it out of draft some hours before the release: that starts the Linux and Windows builds again on the same commit, and the merge waits for them (about 50 minutes for 0.6.0).
2. **After the tag is cut and the release is published:** wait for the three files (the zip, its `.sha256` file and the recorded profile, `.profdata`, about 90 MB) and for the run to end (about two hours, once it has begun), download them, and go through every step. Do this before the release is announced anywhere.
3. **Write down what was found,** in a comment on the release pull request: [the list](#the-list-to-copy) with its ticks, and under each step the lines that its commands printed. Each step is written down as met, or as not met with what it waits for, or, for steps 10 to 13, as not applying because no program in the package has the blocker. None is left out.
4. **A release passes when every step that applies is met.** This page does not decide what is done with a release that does not pass. Whoever merges the release pull request has the list in front of them, and to publish with a step that is not met is a decision for the owner of the repository, written on that pull request.
5. **If a step that was thought to be met turns out wrong after the release is published:** a release note is corrected where it stands (`gh release edit <tag> --notes-file <file> --repo preck-dev/project-sisu`). A package cannot be corrected: take its files off the release (`gh release delete-asset <tag> <file> --repo preck-dev/project-sisu`), fix the fault on `dev`, and cut the next version. The tag stays where it is (step 1).

The commands are run in the root of a clone of the repository, and need `gh` (signed in; reading is enough), `unzip` and `sha256sum`. Start with these lines, which the steps below use. Before the tag, only the first four: there is nothing to download yet. The downloaded files go into a directory of their own, outside the clone:

```sh
repo=preck-dev/project-sisu
tag=v1.2.3                                                # the tag of the release
release=origin/release/${tag#v}                           # its branch, for the commands "before the tag"
git fetch origin --tags
dir=$(mktemp -d)
gh release download "$tag" --repo "$repo" --dir "$dir"    # the zip, its .sha256 file and the profile (about 90 MB)
zip=$dir/shell-${tag#v}-windows-x64.zip
( cd "$dir" && sha256sum -c "${zip##*/}.sha256" )         # must print: <the name of the zip>: OK
```

`grep -c` prints how many lines it found. Where a step says that a command must print `0`, the command also ends with an error code, which means nothing here.

## The list to copy

```markdown
Release checklist (docs/releasing.md) for <tag>

- [ ] 1. The build is made from a tag on `main`; the tag has not moved; the commit of the Boa fork that it pins is reachable
- [ ] 2. The licence page is generated for exactly this build and names its tag
- [ ] 3. Each program in the package can show the page, and a file beside the program holds it
- [ ] 4. `docs/licences-native.md` is up to date for every library in the package
- [ ] 5. `LICENSE` is in the package
- [ ] 6. The terms of use and the privacy notice in the package are the approved ones, and the terms do not limit the rights in the source code
- [ ] 7. No font or other third-party file is in the package that is not on the licence page
- [ ] 8. The release note says where the source of the release is
- [ ] 9. Windows: `SOURCE.txt`, the folder `licences`, and the licence check of the build
- [ ] 10. Lists: the lists file holds cleared lists only, and the release check passes
- [ ] 11. Lists: the lists file is a file of its own, the newest published, and its SHA-256 is written down with the build
- [ ] 12. Lists: the licence page, the notices and the licence text are there, and no PLACEHOLDER is left
- [ ] 13. Lists: the lists file is kept, and it is written down that this release holds it
- [ ] 14. The release note claims no more about screen readers than the statement of what works
- [ ] 15. The program calls itself by the number of the tag
- [ ] 16. `SECURITY.md` is right for this release
- [ ] 17. Windows: a packet capture shows that with a proxy set nothing goes past it
- [ ] 18. Every shape of WebAssembly module ends within the compiler's limits, on Linux and Windows
- [ ] 19. Windows: with a graphics card, every menu and panel is drawn
- [ ] 20. No privacy policy of a search engine was read more than six months ago
- [ ] 21. The engine and unit tests pass on SpiderMonkey, the engine of the release, on Linux and Windows
```

## The licence steps

These eight are the steps of issue #192, in its order.

### 1. The build is made from a tag on `main`

**Rule.** The build is made from a tag on `main`. The tag is never moved and never deleted, and the commit of the Boa fork that the tag pins stays reachable. The licence page (step 2) and the release note (step 8) give the address of the source by its tag, so they are only as good as the tag: a tag that moves makes them name other source than the build was made from.

**Shown by.**

```sh
commit=$(git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}" | sort -k2 | tail -n 1 | cut -f1)
echo "$commit"                                                              # the commit that the tag names on GitHub: write it down with the tick
[ "$commit" = "$(git rev-parse "$tag^{commit}")" ] && echo "same" || echo "NOT the same"    # must print: same (the clone has GitHub's tag)
git rev-list --first-parent origin/main | grep -c "$commit"                 # must print: 1 (the tag is a commit of main itself)
unzip -p "$zip" SOURCE.txt | grep -c "$commit"                              # must print: 1 or more (the build is of that commit)
git show "$tag:Cargo.lock" | sed -n 's|^source = "git+https://github.com/\(Preckster/[^?]*\)?.*#\(.*\)"$|\1 \2|p' | sort -u |
    while read -r fork rev; do
        held="NOT on a preck- branch"
        for branch in $(gh api "repos/$fork/branches?per_page=100" --jq '.[].name | select(startswith("preck-"))'); do
            case $(gh api "repos/$fork/compare/$rev...$branch" --jq .status) in ahead | identical) held="on $branch" ;; esac
        done
        echo "$fork $rev: $held"
    done                                                                    # a line for each fork; none may say NOT
```

- **The first line** reads the tag from GitHub and not from the clone, where an old copy of a tag stays as it was. An annotated tag has two lines there, and the one that ends in `^{}` is its commit.
- **The fourth line** asks for more than that `main` holds the commit somewhere in its history: every commit of `dev` gets there with the next release. It asks whether the tag is one of the commits that `main` itself has stood at, which a tag cut from `main` after the release pull request is.
- **The last command** asks, for each of our changed versions of other projects that `Cargo.lock` of the tag names (Boa, Stylo, WebRender, cssparser, ipc-channel and mozangle), whether a `preck-` branch of that fork holds the pinned commit. The licence page gives the address of each.

Before the tag, the commits are checked for what the tag will hold: the last command with `"$release:Cargo.lock"` in place of `"$tag:Cargo.lock"`.

**What keeps it so.** In the other forks nothing yet. In the Boa fork, rulesets: its `preck-*` branches only move forward, and its tags never move (`gh api repos/Preckster/boa/rulesets --jq '.[].name'`). In this repository nothing enforces it: `gh api repos/preck-dev/project-sisu/rulesets` lists three rulesets, all for branches, and none for tags. It is a rule for people: no `git tag -f`, no forced push of a tag, no `git push --delete origin <tag>`, and no `gh release delete --cleanup-tag`. A release that turns out wrong is followed by the next version. The commit id written down with the tick is how a later reader can tell that the tag is where it was.

### 2. The licence page is generated for exactly this build and names its tag

**Rule.** The page of third-party licences in the package was generated from the crates that this build holds, and its opening paragraph says who makes the build available, where the source is, and the tag (issues #188 and #189).

**Shown by.** The page beside the program in the package. The zip holds `preck-shell.exe`, so the page is `LICENCES.html` at the top of the zip: the file `preck/shell/LICENCES.html`, which is also compiled into the program (issue #189 makes it for each program, issue #190 puts it beside the program).

```sh
page=LICENCES.html
unzip -p "$zip" "$page" | grep -c 'made available by Preck.Dev'    # must print: 1
unzip -p "$zip" "$page" | grep -c 'Servo Project</a>'              # must print: 0 (the sentence of Servo's own page)
unzip -p "$zip" "$page" | grep -c 'PLACEHOLDER'                    # must print: 0
unzip -p "$zip" "$page" | grep -o 'at the tag or commit [^<]*'     # must print: at the tag or commit <the tag>.
```

The last line prints what stands where the tag belongs, to be read: a count of the lines that hold the tag would also pass a page that names `v0.2.0-rc.1` for the release `v0.2.0`. It is the line that shows the tag was filled in: the pages that are checked in say `at the tag or commit named in the release that holds this build.`, which holds no placeholder, so the third line passes on a page that was never filled. The release build closes that gap itself: `python3 etc/ci/licence_pages.py fill <tag>` fails unless each page holds that phrase exactly once, the build then checks that `preck/shell/LICENCES.html` holds `at the tag or commit <tag>.`, and the step that opens the zip fails unless `LICENCES.html` in it names the tag and holds no `PLACEHOLDER` ([checks/releases.md](checks/releases.md#releases)).

**That the page is the one for this build, and not an older one,** is shown by the check that issue #189 added: the pages stay checked in, and `python3 etc/ci/licence_pages.py check`, which the `Dependencies` check runs on every pull request, fails when a page is not what `cargo-about` writes for the current `Cargo.lock`, manifests, `about.toml` and `etc/about.hbs` ([how the pages are made](building.md#how-the-licence-pages-are-made)). There is one page for each program (`resources/resource_protocol/license.html` for servoshell, `preck/shell/LICENCES.html`, `preck/headless/LICENCES.html`), each made from the packages and features of that program. Before the tag, run that check on the tip of the release branch (`git switch --detach "$release" && python3 etc/ci/licence_pages.py check`, which needs `cargo-about`), and `git show "$release:preck/shell/LICENCES.html" | grep -c 'Servo Project</a>'` must print `0`.

**Today.** Met, once a release build has filled in the tag: the template has the paragraph (issue #188), the pages are written for each program and held to `Cargo.lock` by a check (issue #189), and the release build puts its tag in before it compiles. The pages of servoshell and `preck-shell` are made with SpiderMonkey, the engine of a release, named by its features (`etc/ci/licence_pages.py`), so the page of servoshell may list a few packages that the published build does not hold (the Windows download builds it with `--media-stack dummy`): too many, never too few.

### 3. Each program in the package can show the page, and a file beside the program holds it

**Rule.** A person can read the licences from the program itself, with no network, and can read them without starting it: a file beside the program holds the same page (issue #190; [rule FN7 of the first-run screen](design/first-run.md#52-the-rules) calls it the third file beside `TERMS.txt` and `PRIVACY.txt`).

**Shown by.** The file `LICENCES.html` among the files at the top of the package (a package with several programs has `LICENCES-<program>.html` for each), and the way each program shows the page: `preck-shell.exe --licences` opens the window on it, `preck-shell.exe --write-licences FILE` writes it, and `preck-headless licences` writes it ([shell.md](shell.md#the-licences-and-the-address-of-the-source), [headless.md](headless.md#the-licences-and-the-address-of-the-source)). Each program's `--help` ends with the address of the source.

```sh
unzip -Z1 "$zip" | grep -v / | grep -v -i '\.dll$'     # the files beside the program: LICENCES.html must be one of them
```

**Today.** Met for `preck-shell`: the Windows download and the zip of a release hold `LICENCES.html`, and the collect step and the step that opens the zip fail without it. `preck-headless` is in no package yet; it has the command, and the file comes with its first package.

### 4. `docs/licences-native.md` is up to date for every library in the package

**Rule.** Every library in the package that is not a Rust crate, whether it lies beside the program or is linked into it, is in `docs/licences-native.md`, for each platform we build for, with its version, its licence, where its licence text is, and how a published build gives its notice (issue #191).

**Shown by.** The file `docs/licences-native.md` at the tag, read beside the list of libraries in the package:

```sh
git cat-file -e "$tag:docs/licences-native.md" && echo "the document is there"    # must print: the document is there
unzip -Z1 "$zip" | grep -i '\.dll$' | sort                                        # each of these has its place in the document
```

Before the tag, the first line with `$release` in place of `$tag`.

The document writes each file name out in full in its section 1.1, so that the second list can be read against it, and its last section, "How to check this page again", has the command for the code that is compiled into the programs (its section 1.2). One thing no command shows: the licence page has a part, "Libraries that are not Rust crates", that holds the notices of that code as they stood when it was written. If a crate of section 1.2 has another version than at the last release (`git diff <the last tag> "$tag" -- Cargo.lock`), that part is read again, and the tick says who read it.

**Today.** The document exists since issue #191, for the Windows download and the Linux build, so the step can be ticked for a tag that holds it. Its section 5 lists what it has not settled.

### 5. `LICENSE` is in the package

**Rule.** The package holds the Mozilla Public License 2.0 as the repository has it.

**Shown by.** The two sums are the same:

```sh
unzip -p "$zip" LICENSE | sha256sum
git show "$tag:LICENSE" | sha256sum
```

The release build fails without the file ([checks/releases.md](checks/releases.md#releases), point 6), so a zip that is attached has it; the two lines show that it is the right one.

### 6. The terms of use and the privacy notice in the package are the approved ones

**Rule.** The package holds the terms of use and the privacy notice in the versions that a lawyer and the owner have approved, and no draft and no placeholder ([rules FN7 to FN9 of the first-run screen](design/first-run.md#52-the-rules)). The terms do not limit the rights in the source code.

**Shown by.** The two files at the top of the package, `TERMS.txt` and `PRIVACY.txt`. The first line of each is its identifier, and it is the identifier of the approved version: the last in the list of versions, which the archive of the legal texts keeps (issue #178).

```sh
unzip -Z1 "$zip" | grep -c -E '^(TERMS|PRIVACY)\.txt$'              # must print: 2
unzip -p "$zip" TERMS.txt | head -n 1                              # for example terms-0001
unzip -p "$zip" PRIVACY.txt | head -n 1                            # for example privacy-0001
unzip -p "$zip" TERMS.txt PRIVACY.txt | grep -c 'PLACEHOLDER'      # must print: 0
```

That the terms do not limit the rights in the source code is not for the person who ticks to judge. It is settled when the terms are approved, and the tick names the approved version. The check on release builds that the first-run screen asks for ([test FT5](design/first-run.md#135-ft5-the-words)) looks at the same things from inside the build: no PLACEHOLDER in any string, in the list of versions or in the two files, the two files the same as the texts that the screen shows, and their identifiers the last of the list of versions.

**Today.** Not met. No text has been approved (issue #172 is open), and the archive does not exist (issue #178). The first-run screen is built and switched off (issue #553): only `--first-run` shows it, with marked places where the texts belong, and `etc/ci/check_legal_texts.py` fails a release build that shows it by default while a marked place is left. A package holds neither file, and the first command prints `0`.

### 7. No font or other third-party file is in the package that is not on the licence page

**Rule.** Whatever travels in the package and comes from another project is named on the licence page, with its licence.

**Shown by.** The commands below, and a person who reads the list that they write.

```sh
# Fonts. Must print nothing, or only files that the licence page names.
unzip -Z1 "$zip" | grep -i -E '\.(ttf|otf|ttc|woff2?|pfb|bdf)$'

# Everything that is not a program, a library (step 9), README.txt, or a file of steps 2, 5, 6 and 9. Must print nothing:
# the window reads no file of `resources`, so the package holds no such folder (issue #2736).
unzip -Z1 "$zip" | grep -v -E '^(preck-shell\.exe|preck-wasm-compiler\.exe|LICENSE|README\.txt|SOURCE\.txt|TERMS\.txt|PRIVACY\.txt|LICENCES(-preck-wasm-compiler)?\.html|licences/.*|[^/]*\.dll)$' | grep -v '/$'

# The files that are compiled into the program and that this fork added. Each is ours, or has a row in docs/licences.md and a place on the licence page.
git diff --name-only --diff-filter=A origin/servo-upstream "$tag" -- components/default-resources/resources
```

The list of the package compares names, and not what the files hold. The files of `components/default-resources/resources` are inside the program, and most came with Servo. [licences.md](licences.md#files-from-other-projects-that-came-with-servo) says that such files keep the notices Servo left with them, and that it does not list them, so the commands do not settle them: whoever ticks reads the folder and writes down, for each file that is another project's work, where the licence page names it.

Before the tag, for what the tag will hold: `git ls-tree -r --name-only "$release" components/default-resources/resources | grep -i -E '\.(ttf|otf|ttc|woff2?|pfb|bdf)$'` must print nothing, and the last command above, with `"$release"` in place of `"$tag"`, lists what the fork has added.

**Today.** Not met in 0.9.0. There no font lies in the package as a file, but the program for Linux holds one that its licence page does not name. The 31 files under `resources` were read one by one; two are ours, the others came with Servo. The review that found this is [licences-review-0.9.0.md](licences-review-0.9.0.md), fixes B, D and G. All three are made since. 0.9.1 holds B and D; G is not in it, its downloads still hold the folder `resources`. The next release is the first that holds all three: since issue #2733 the page names every font inside the two programs (the release builds fail otherwise, `etc/ci/check_fonts.py`) and, for `public_domains.txt`, `hsts_preload.fstmap` and `gatt_blocklist.txt`, their origin, licence and source; since issue #2736 no download of a release holds the folder `resources`. Three of the files are data from other projects. For two, the commands that fetch them say so (`python/servo/bootstrap_commands.py`): `public_domains.txt`, the list of public suffixes from publicsuffix.org, and `hsts_preload.fstmap`, made from the Chromium project's list of sites that are reached over HTTPS only. The third, `gatt_blocklist.txt`, names in its own first lines the project it comes from and where that project's licence is.

### 8. The release note says where the source of the release is

**Rule.** The note of the release on GitHub gives the address of the source at the tag.

**Shown by.**

```sh
gh release view "$tag" --repo "$repo" --json body --jq .body | grep -o "https://github.com/$repo/tree/[-0-9A-Za-z._]*"
# must print: https://github.com/preck-dev/project-sisu/tree/<the tag>, and no address of another tag
```

The command prints each address of that kind in the note, to be read: a count would also pass a note that names `v0.2.0-rc.1` for the release `v0.2.0`. A line such as "Source of this release: `https://github.com/preck-dev/project-sisu/tree/<tag>`" is enough. The note is written when the release is created, so this is a step for before publishing as well.

## The licence files of the Windows build

### 9. `SOURCE.txt`, the folder `licences`, and the licence check of the build

**Rule.** The Windows zip holds `SOURCE.txt`, which names the tag, the commit and where the source of the build is, and says that the programs are built without GStreamer (issue #269), and a folder `licences` with the licence text of every library that lies beside the program. The texts and their index are kept in `docs/third-party-licences/windows-build/`, all but the note that Visual Studio ships for the Visual C++ runtime, which the build takes from the runner (issue #122; [checks/windows-download.md](checks/windows-download.md#the-windows-download), "Licences in the download").

**Shown by.** The line that the build's licence check printed, and the files in the zip:

```sh
run=$(unzip -p "$zip" SOURCE.txt | sed -n 's/.*run \([0-9][0-9]*\) of the release build.*/\1/p')
job=$(gh api "repos/$repo/actions/runs/$run/jobs" --jq '.jobs[] | select(.name == "Windows zip of the browser window") | .id')
gh api "repos/$repo/actions/jobs/$job/logs" | grep 'Licence check passed'      # one line: five DLLs, and "no GStreamer"
unzip -p "$zip" SOURCE.txt | grep -c -F "release $tag,"                        # must print: 1
unzip -Z1 "$zip" | grep -c -i '\.dll$'                                         # must print: 5, the DLLs of docs/licences-native.md section 1.1
unzip -Z1 "$zip" | grep -i -E '(^|/)(gst|avcodec|avformat|swresample)'                  # must print nothing: no GStreamer, no FFmpeg
gh api "repos/$repo/actions/jobs/$job/logs" | grep 'and not the other engine'     # one line: preck-shell.exe and the engine of the release (issue #2209)
unzip -Z1 "$zip" | grep -c 'preck-wasm-compiler'                               # must print: 0 for a release on SpiderMonkey
```

The check itself fails the build, and nothing is attached, if a DLL has no line in the index, if a text that the index names is missing, or if anything of GStreamer is in the zip or imported by the program (`etc/ci/collect-windows-build.ps1`, [checks/windows-download.md](checks/windows-download.md#the-windows-download)). A zip made before issue #269 (such as the one of `v0.2.0-rc.1`) has 91 DLLs and a `gstreamer-version:` line in its index, and does not pass this step.

## The version

### 15. The program calls itself by the number of the tag

**Rule.** About, `preck-shell --version` and the report about a broken site show the number of the tag and nothing else (issue #963; 0.3.0 was published saying 0.2.0).

**Shown by.** Before the tag, on the commit that the tag will be cut from, with the tag that it will get:

```sh
git switch --detach "$release"
python3 etc/ci/check_release_version.py "$tag" preck/shell/Cargo.toml   # must print: The tag <tag> names the version of the program.
```

After the build, the line that the release build printed when it asked the program from the unzipped zip:

```sh
run=$(unzip -p "$zip" SOURCE.txt | sed -n 's/.*run \([0-9][0-9]*\) of the release build.*/\1/p')
job=$(gh api "repos/$repo/actions/runs/$run/jobs" --jq '.jobs[] | select(.name == "Windows zip of the browser window") | .id')
gh api "repos/$repo/actions/jobs/$job/logs" | grep -o 'preck-shell.exe --version says: .*'   # must show: preck-shell <the number of the tag>
```

The release build fails, and attaches nothing, if the tag and the version differ or the program says anything else ([checks/releases.md](checks/releases.md#releases)).

## The security policy

### 16. `SECURITY.md` is right for this release

**Rule.** [`SECURITY.md`](../SECURITY.md) says which version gets security fixes (the newest release, and no older one), its direct link for a private report opens the form of this repository, and it gives the goal of [security-releases.md](security-releases.md#the-goal) as a goal and not as a promise (issue #1087).

**Shown by.** The page as GitHub shows it, which is the one on `dev`, the default branch. Run this before the tag and again after the release is published:

```sh
git fetch origin
git show origin/dev:SECURITY.md | grep -c "https://github.com/$repo/security/advisories/new"   # must print: 1
gh api "repos/$repo/private-vulnerability-reporting" --jq .enabled                             # must print: true
git show origin/dev:SECURITY.md | sed -n '/^## Supported versions/,/^## Scope/p'             # to be read
```

The person who ticks reads what the last line prints: it is still true with this release among the releases, it names no version that this release has made old, and its goal is the one on the page of security releases. If something is not so, the page is changed on `dev` before the tick.

## The blocker's lists

Steps 10 to 13 are what [the specification of the blocker's lists](design/blocker-lists.md) asks of a release, as it stands after the legal review (issue #252). They apply to a package in which a program has the blocker. Rule BJ10 puts a lists file into every such build, so a package with a blocker and without a lists file is not let off: it fails step 11.

**Today** the browser window has the blocker (issue #248), and starts it only when it is given a lists file (`--lists FILE`, [shell.md](shell.md#the-content-blocker-issue-248)). No lists file is in the repository or in a package, no job builds one, and by [rule BL5](design/blocker-lists.md#31-the-rules) no list may be shipped yet. [Section 3.5](design/blocker-lists.md#35-what-a-release-may-hold) of the specification has a row for this state, and its answer to "May a release with a blocker go out?" is "no: there is no list to block with, since the things the answers ask for are not built (BL5)". So for a zip of the browser window the four steps apply and are not met. The release check that they name, test BT7, is not written; the tests that exist are BT1, BT3, BT4, BT5 and BT8 ([tests of `preck-blocker`](checks/tests/preck-blocker.md)). Until it is, its cases exist only in the model in `docs/design/blocker-lists/model/` (`node examples.mjs`), which tries it on made-up packages; no real package can be checked.

### 10. The lists file holds cleared lists only, and the release check passes

**Rule.** The lists file in the package holds no list whose row in the job's table is not cleared (BL5), and the package passes the release check ([test BT7](design/blocker-lists.md#10-tests); [section 10.1](design/blocker-lists.md#101-the-checks-of-a-release-worked) works thirteen packages). The file that the job builds for test builds fails this check, which is what keeps it out of a release.

**Shown by.** What the release check of test BT7 prints for the package.

### 11. The lists file is a file of its own, the newest published, and its SHA-256 is written down

**Rule.** [Rule BJ10](design/blocker-lists.md#81-the-rules): the lists file lies in the package as one file of its own, beside the program. It is never built into the program, and no compiled copy of the lists is in the package. It is the newest file that the job had published when the build was made, and its SHA-256 is in the component list of the build.

**Shown by.** The lines of the release check for these points, and `sha256sum` of the lists file from the package beside the component list of the build and beside the job's record of its newest published file.

**Today.** The component list that the roadmap asks for is not generated yet.

### 12. The licence page, the notices and the licence text are there, and no PLACEHOLDER is left

**Rule.** [Rule BL8](design/blocker-lists.md#31-the-rules) and test BT7:

- for every list in the file, the page of licences and notices shows the lines of [section 3.6](design/blocker-lists.md#36-what-the-browser-shows), and the text of the GNU General Public License, version 3, can be shown from the page with no network;
- that text is among the licence texts of the package, whole and unchanged: 35,149 bytes, SHA-256 `3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986`;
- the notices in the lists file have a paragraph for each list and end with the same text;
- the package's licence field names the licences of the lists, where the kind of package has such a field (a zip has none);
- the word PLACEHOLDER is nowhere in the notices or in the table of contents. It stands today for three values that are the owner's to give ([note 5 of section 12](design/blocker-lists.md#12-for-the-owner-and-for-the-legal-counsel)).

**Shown by.** The lines of the release check for these points, and `sha256sum` of the licence text in the package beside the sum above.

### 13. The lists file is kept, and it is written down that this release holds it

**Rule.** [Rule BJ9](design/blocker-lists.md#81-the-rules) says: "Each published file is kept while it or a release holding it is offered, and three years after. The job's record is kept for ten years." [Section 8.4](design/blocker-lists.md#84-what-is-kept-worked) gives worked examples, and says when a file counts as offered: while the host serves it, and while a release that holds it can still be had. The three years are counted from the last such day. For a release that means three things. The lists file in the package is one that the job published, so it is in the store of published files. It is written down which release holds which lists file. And the day on which a release stops being offered, because its files are taken off or the release is deleted, is written down too, since the last day cannot be told without it. The specification does not say where these two things are written down. That it is the store's record is this page's reading, and a judgement.

**Shown by.** The entry for the SHA-256 of step 11 in that record, naming this tag.

**Today.** The store does not exist ([note 4 of section 12](design/blocker-lists.md#12-for-the-owner-and-for-the-legal-counsel)).

## The release note

Steps 8 and 14 are both about the note of the release. Step 8 stands with the licence steps above, where the issue has it.

### 14. The release note claims no more about screen readers than the statement of what works

**Rule.** Whatever the note says about screen readers and other assistive tools, it says no more than the statement of what works in [section 8 of the page-content document](design/accessibility-page-content.md#8-how-honest-a-claim-can-be): the quoted paragraph that begins "With a preference switched on". The same section names the words that would be untrue of pages while levels 3 and 4 of its table do not hold; none of them is in the note. The safest note quotes the statement word for word, or says nothing on the subject. The same holds for `README.txt` in the package.

**Shown by.** Every line that these two commands print has been read beside the statement. The check that holds the repository's own documents to the statement (`etc/ci/check_accessibility_claims.py`, a step of `Style`, issue #159) reads neither a release note nor the files of a package, which is why this step is a person's:

```sh
words='screen.?reader|assistive|accessib|a11y|braille|UI Automation|NVDA|Narrator|JAWS|VoiceOver|TalkBack|Orca'
gh release view "$tag" --repo "$repo" --json body --jq .body | grep -n -i -E "$words"
unzip -p "$zip" README.txt | grep -n -i -E "$words"
```

If the statement itself has been revised since the last release, the note follows the revised one.

## The proxy

### 17. Windows: a packet capture shows that with a proxy set nothing goes past it

**Rule.** The leak test of the proxy does not run on Windows ([the design of proxy settings](design/proxy.md), section 7). Before a release whose Windows window has proxy settings, the build is run on Windows with a proxy set while the computer's network traffic is captured, and the capture holds no connection and no name lookup of the browser but those to the proxy. The pages tried are those of the rows of `etc/ci/check_proxy_leaks.py`, a download, an HTTPS page for the certificate checks, a start with no page, and a start at a `file:` address of another computer (XP16), where Windows may look nothing up and may open no connection of file sharing (TCP 445 or 139).

**Shown by.** The script `etc/ci/check-proxy-windows.ps1` on the commit of the release, as a [job started by hand](checks.md#jobs-by-hand) with `system=windows`: it builds the window with the engine of a release (`RELEASE_ENGINE` in `release-build.yml`) and runs `etc/ci/check_proxy_windows.py`, which records the firewall's log, the log of the DNS client, a packet capture (`pktmon`) and Windows' trace of calls between processes, without a proxy as the control, with an HTTP proxy and with SOCKS5. The job is green and its `report.txt` ends with `every run is ok`; write the run down with the tick. The HTTPS page has a certificate of an authority that the script makes with `openssl` and puts in the computer's store of roots while it runs. Only that certificate names the hosts of its revocation, so no service of Windows has a reason to look one up. Without a proxy the browser looks them up, and that run, judged as one with a proxy, must fail. A lookup that a service of Windows made is reported with the service's name; which program had it make the lookup, the records cannot show, and the report says so. A job's log and results are public: for a change that may open a way past the proxy, run the script on a Windows of your own, as an administrator. The job builds the debug build, so it shows what the code does, not what the package holds. It also has the dummy media player, so the rows `video.invalid` and `audio.invalid` may not reach the proxy and nothing is required of them; a lookup or a direct connection for them still fails the run. Windows' logs can miss a connection or a lookup of the runner's own programs: what the capture holds and no log of that run names passes only if a log of another run of the same job names it for one of a fixed list of those programs (`RUNNER_PROGRAMS` and `provjobd` in the script; never `svchost.exe` or `system`), as an outbound connection or a lookup, and never for a name of the pages, an address that the browser or the proxy used, ports 139 and 445 or UDP to 443; the report shows each as `passed:`, with the program and the run. A packet can also hold a logged name in another form, with a DNS suffix of the computer behind it or as a NetBIOS name (32 letters, UDP port 137): it counts as logged by that run's log of the DNS client, and is shown as `passed:` with that name and who asked. Never for a name that the browser or the proxy asked for in any run, a name of the pages, a test name or `wpad`. Windows also searches for a proxy by itself now and then (it looks up the name `wpad`), with no browser running too. A service makes that lookup, so the script goes by the programs that had it search, which the trace of calls names: if the browser is one of them in a run with a proxy, the run fails, with a lookup or without. It also fails if the trace lost events, does not say whether it did, or holds no call of the browser. A lookup of `wpad`, in the log of the DNS client or in the capture, passes only if no program but the runner's own had Windows search in that run, and is shown as `passed:` too. The control must show the browser having it search, or the trace proves nothing. Not covered: the system's location service, which is not asked while a proxy is set (XP15) but which the job does not drive through a site's question.

## The compiler of WebAssembly

### 18. Every shape of module ends within the limits

**Rule.** The builds on Boa compile a WebAssembly module in a process of its own, which has limits on its memory and its time. Every shape of module that is known to be slow or large (`preck/wasm-compiler/tests/shapes/`) is compiled, or ends at a limit, in a release build on Linux and on Windows (issue #2121). The step applies to every release, so that the test cannot rot before a release is built on Boa.

**Shown by.** The two jobs of the workflow [`Release checks`](../.github/workflows/release-checks.yml) on the release pull request, which starts them. Each prints a line for every shape: its name, the time and how it ended. Run this before the release pull request is merged:

```sh
run=$(gh run list --repo "$repo" --workflow release-checks.yml --commit "$(git rev-parse "$release")" --limit 1 --json databaseId --jq '.[0].databaseId')
gh run view "$run" --repo "$repo" --json jobs --jq '.jobs[] | "\(.name): \(.conclusion)"'   # must print: two jobs, each success
```

A run takes about 20 minutes, once it has begun. The times of the first run are in [measurements/wasm-module-shapes.md](measurements/wasm-module-shapes.md).

## The menus and panels

### 19. Windows: with a graphics card, every menu and panel is drawn

**Rule.** The released program, on a computer with a graphics card, draws each menu and panel, with the graphics renderer and with the processor's. The checks' machines have no card (issue #2348).

**Shown by.** The script `etc/ci/check-menus-and-panels.ps1`, the same that the Windows check runs on every pull request, run on the released zip by somebody logged in to the desktop of a Windows computer with a graphics card. Set the display scale of the computer to 100 % first (Settings, System, Display, Scale): the script looks at places in real pixels, and at another scale it may fail although everything is drawn. Run it from a clone at the release's tag, so that its list of menus and panels is that of the program, and leave the mouse and the keyboard alone while it runs:

```powershell
git switch --detach v1.2.3                                # the tag of the release
Expand-Archive shell-1.2.3-windows-x64.zip $env:TEMP\trial
powershell -ExecutionPolicy Bypass -File etc\ci\check-menus-and-panels.ps1 -Shell $env:TEMP\trial\preck-shell.exe
# must end with: every menu and panel is drawn
```

Write the name of the card and the last line down with the tick. A virtual machine with a card counts; say that its screen is virtual.

## The search engines

### 20. No privacy policy of a search engine was read more than six months ago

**Rule** (1 January 2027, issue #2666). The window says of each search engine what its privacy policy says, and the day on which it was read. Before a release, every policy read more than six months earlier is read again: the answers, the sentences and the day are corrected in [search-engines.md](design/ux/search-engines.md) and in `preck/shell/src/search_engines.rs`.

**Shown by.** This prints the day, which is not more than six months before the release:

```sh
git show "$release":preck/shell/src/search_engines.rs | grep 'pub const READ_ON'
```

## The tests on the release's engine

### 21. The engine and unit tests pass on SpiderMonkey

**Rule** (issue #2806). The checks of a pull request run `mach test-unit` on Boa only, and the release is built with SpiderMonkey. So the tests run on SpiderMonkey, on Linux and on Windows, on the code of the release.

**Shown by.** This command, run on both systems from an unchanged tree of the release branch, before the release pull request is merged ([building.md](building.md#building-with-spidermonkey); on Windows `.\mach`):

```sh
./mach test-unit --features spidermonkey            # must end with no test failed
```

The engine tests are those of the package `servo`, among them. Write down the commit and the line of nextest's summary for each system. A release from a tag without this step in its tree needs the manifests changed by hand.

## What cannot be ticked today

As of 11 December 2026; step 6 as of 25 December 2026.

| Step | What is missing | Waits for |
| --- | --- | --- |
| 6 | No approved terms and no approved privacy notice, and no archive. The first-run screen ([first-run.md](design/first-run.md)) is built; its steps with these texts are switched off until the texts are there | #172 and #178 |
| 7 | The files that came with Servo and travel in the package have not been gone through one by one | A person's reading |
| 10 to 13 | The browser window has the blocker, and there is no list that may be shipped, no lists file, no job that builds one, no release check, no store and no component list | The follow-ups of the lists' specification, and the component list that the roadmap asks for |

Steps 1 to 5, 8, 9, 14, 15, 16, 17, 18, 19, 20 and 21 can be ticked today (step 3 for `preck-shell`, the only program in a package; step 2 once the release build has filled in the tag, which it does by itself).

## Tried

The commands of steps 1 to 9 and 14 were run on 11 December 2026 against the one release that has a zip, the test build `v0.2.0-rc.1`. Its note says that it is a test build made from `dev` and not a release, and it does not pass, as is to be expected of one:

| Step | What the commands printed | Met? |
| --- | --- | --- |
| 1 | `same`; `0`: the tag's commit is not a commit of `main` itself. `SOURCE.txt` names the commit; the Boa commit is on `preck-0.22` (`ahead`) | No |
| 2 | `0`, `1`, `0`, and nothing where the tag belongs: Servo's sentence, and no tag | No |
| 3 | `LICENSE`, `README.txt`, `SOURCE.txt`, `preck-shell.exe` | No |
| 4 | The document is not at the tag, which is older than it; 91 DLLs, the same 91 that the document lists since | No |
| 5 | The two sums are the same | Yes |
| 6 | `0`: no `TERMS.txt`, no `PRIVACY.txt` | No |
| 7 | No font; 29 other files, all of the tag, none added by this fork | Not read one by one |
| 8 | Nothing: the note gives no address | No |
| 9 | `Licence check passed: 91 DLLs, each covered by a line of licences\index.txt; GStreamer 1.22.8`; `1`; 91 DLLs; `gstreamer-version: 1.22.8` | Yes |
| 14 | Nothing, from the note and from `README.txt` | Yes |

Steps 10 to 13 have nothing to be tried on: the program in that zip is from before the blocker. The same commands of step 1 on `v0.1.0`, a release with no zip, print `same` and `1`. One command that would be the obvious one does not work with GitHub CLI 2.46.0: `gh run view <run> --log` printed nothing for that run, which is why step 9 reads the log of the job through `gh api`.

## What this list does not hold

- **How to cut, merge and publish a release,** and what to do when the build fails: [`CONTRIBUTING.md`](../CONTRIBUTING.md#branches-and-releases) and [checks/releases.md](checks/releases.md#releases).
- **The checks of a release that other specifications ask for and that this list does not name,** for instance [test UT9 of own requests](design/own-requests.md#129-ut9-release-checks). They come with the features they test.
- **The name and the logo.** The browser has no name yet ([README](../README.md#name-and-logo)).

When a step changes, for instance because an issue above is closed, the pull request that closes it changes the step here, takes its row out of the table, and names the command.
