/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// skip-unless CARGO_FEATURE_TESTBINDING

// https://testutils.spec.whatwg.org/

[Exposed=(Window,Worker), Pref="dom_testutils_enabled"]
namespace TestUtils {
  [NewObject] Promise<undefined> gc();
};

// Ours: what the script engine keeps of the scripts that it has read (`js::kept_scripts`). 0 on SpiderMonkey.
partial namespace TestUtils {
  // Documents of one script thread with the same number share it.
  unsigned long long readerGroup();
  // All that this process keeps.
  unsigned long long keptScriptBytes();
};

// Ours: how many texts of `<style>` elements this script thread keeps to share.
partial namespace TestUtils {
  unsigned long long keptStyleTexts();
};

// Ours: a promise that stays pending. Another thread held it and has let go of it before this returns.
partial namespace TestUtils {
  [NewObject] Promise<undefined> promiseDroppedElsewhere();
};
