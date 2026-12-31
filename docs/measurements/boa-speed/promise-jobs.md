<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What promise jobs cost on Boa, and how many a page runs

Issue 2487, 31 December 2026, `dev` at `5691fd646d`. A million chained `.then` had taken 2.3 s with Boa and 0.42 s with SpiderMonkey (issue 1955). **Nothing was changed:** on the five recorded pages the jobs are under 1 % of the time until the page can be used, even if a job cost nothing.

The browser was a release build without a recorded profile, with a line added to `preck/js/src/boa/jobs.rs` that counts the jobs of each thread (not merged). The machine had other work (load 8 to 11). SpiderMonkey was not measured again.

## The jobs of the recorded pages

One replay of each recording ([`replay/`](replay/README.md)), all jobs of the whole visit, so at least as many as until the page can be used. A job is taken at 3 µs, the most that a median of the loops below gives. The times until the page can be used are the fastest of three rounds of `until-usable-20261230.tsv`, which are visits of another day.

| Position | Jobs | All of them at 3 µs | Time until usable | Share |
| --- | --- | --- | --- | --- |
| 14 | 7,266 | 22 ms | 18.0 s | 0.1 % |
| 57 | 801 | 2 ms | 1.5 s (not in that table: the script thread's processor time in the replay) | 0.2 % |
| 78 | 2,113 | 6 ms | 4.9 s | 0.1 % |
| 89 | 3,385 | 10 ms | 3.2 s | 0.3 % |
| 100 | 38,185 | 115 ms | 14.5 s | 0.8 % |

Position 100 is the nearest to 1 %: it would take 3.8 µs for each job. The jobs of a page may cost more than those of a small loop, which was not measured; what their functions do is the page's own work and is not won by a faster job.

## Four loops

[The loops](#the-loops) at the end of this page, run in a headless servoshell. Time for one round, the median of 20 runs of the size of a busy page (38,000 jobs or so):

| Loop | A round | Jobs in a round | A job |
| --- | --- | --- | --- |
| `chain`: one `.then` | 2.4 µs | 1 | 2.4 µs |
| `await_value`: `await` of a settled promise | 0.95 µs | 1 | 0.95 µs |
| `await_call`: `await` of another `async` function | 2.2 µs | 1 | 2.2 µs |
| `all_few`: `await Promise.all` of three | 12 µs | 4 | 3 µs |

**Where the time goes,** from samples of the script thread's processor time (199 a second, [`pages/sampler.py`](pages/sampler.py); not a count of cycles), with larger runs (a chain of 1,000,000, 200,000 to 2,000,000 rounds of the others). A sample belongs to the collector if it is in a collection, and else to the innermost function of the engine or of the browser that it is in.

| Loop | Collector | Engine | Browser |
| --- | --- | --- | --- |
| `chain` | 60 % | 35 % | 5 % |
| `await_value` | 20 % | 55 % | 25 % |
| `await_call` | 25 % | 63 % | 13 % |
| `all_few` | 26 % | 65 % | 9 % |

- **`chain`** (why it is not within twice SpiderMonkey). `then` is 76 % of the samples, and 67 % are in `PromiseCapability::new`: the new promise is made through the constructor, with a function for the executor and two resolving functions. The collections that start there are counted in it. A million promises are pending at once, and each collection marks what lives.
- **`await`.** The opcode is 60 % of `await_value`: `perform_promise_then` 16 %, making the two functions that resume 15 %, and the browser's `make_job_callback`, which looks up the incumbent global for each of them, 9 % (the figures hold one another's callees).
- **What the browser adds to a job:** entering the realm and finding its global, the entry and incumbent settings, and the lookup of the global scope (`GetNonCCWObjectGlobal`, `GlobalScope::from_object`). The queue itself (`Jobs::run_jobs`) has about 1 % of its own or less, and the checkpoint runs once for all the jobs of a loop.

If a page is found where jobs matter, the first two things to look at are the functions made for each `then` and `await`, and the incumbent global asked for at each callback.

## The loops

`run(name, n)` returns a promise of the milliseconds that `n` rounds took.

```js
const LOOPS = {
    chain(n) {
        let p = Promise.resolve(0);
        for (let i = 0; i < n; i++) p = p.then(v => v + 1);
        return p;
    },
    async await_value(n) {
        const settled = Promise.resolve(1);
        let sum = 0;
        for (let i = 0; i < n; i++) sum += await settled;
        return sum;
    },
    async await_call(n) {
        async function inner(x) { return x; }
        let sum = 0;
        for (let i = 0; i < n; i++) sum += await inner(1);
        return sum;
    },
    async all_few(n) {
        let sum = 0;
        for (let i = 0; i < n; i++) {
            const [a, b, c] = await Promise.all([1, Promise.resolve(2), 3]);
            sum += a + b + c;
        }
        return sum;
    },
};
const EXPECT = { chain: n => n, await_value: n => n, await_call: n => n, all_few: n => 6 * n };

async function run(name, n) {
    const start = Date.now();
    const result = await LOOPS[name](n);
    const ms = Date.now() - start;
    if (result !== EXPECT[name](n)) throw new Error(name + ": wrong result " + result);
    return ms;
}
```
