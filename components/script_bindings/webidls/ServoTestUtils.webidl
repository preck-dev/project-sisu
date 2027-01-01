/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// skip-unless CARGO_FEATURE_TESTBINDING

// This interface is entirely internal to Servo, and should not be accessible to
// web pages.

[Exposed=(Window,Worker), Pref="dom_servo_helpers_enabled"]
namespace ServoTestUtils {
  [Exposed=Window, Pref="layout_animations_test_enabled"]
  undefined advanceClock(long millis);

  // How many elements wait to be styled again, as right after `advanceClock` (issue #2208).
  [Exposed=Window]
  unsigned long pendingRestyleCount();

  // Boa: collects at every allocation of this page's script thread while on (issue #2056). Gives whether it is
  // on, which on SpiderMonkey it never is.
  [Exposed=Window]
  boolean collectAtEveryAllocation(boolean on);

  undefined crashHard();

  // From now on this thread's sends to the canvas and WebGL threads are refused, so that nothing
  // it asks them is answered (issue #2327).
  undefined cutOffDrawingThreads();

  [Exposed=Window]
  LayoutResult forceLayout();

  // How many boxes the last display list left out as too far from the visible area (issue #2357).
  [Exposed=Window]
  unsigned long leftOutOfLastList();

  // Highlight a node as the inspector does, or nothing with `null`.
  [Exposed=Window]
  undefined highlightNode(Node? node);

  undefined js_backtrace();

  // How many WindowProxy objects this page's script thread keeps (issue #2056).
  [Exposed=Window]
  unsigned long windowProxyCount();

  undefined panic();
  // A panic that leaves a DOM object half made (issue #1816).
  undefined panicWithAnUnfinishedObject();
  // In a worker: its thread panics while it ends it, after its script has run (issue #1883).
  undefined panicWhenTheWorkerEnds();
  // "left,destroyed": what became of the runtimes of the threads that ended by a panic.
  DOMString panickedRuntimes();

  // Say `times` over, to the first process, what it refuses as breaking its rules: a message
  // for a page that this process does not hold (check 50 ends such a process).
  [Exposed=Window]
  undefined speakForAnotherPage(unsigned long times);

  // From now on this page's script thread states no sandboxing flags to the constellation, as a
  // process that was taken over could.
  [Exposed=Window]
  undefined stateNoSandboxingFlags();

  // Switches service workers on in this process only, not in the first one. Pages that are
  // made after the call have them.
  [Exposed=Window]
  undefined turnOnServiceWorkersHere();

  undefined ensureAccessibilityActive();

  // How many blobs and files this global keeps the data of.
  unsigned long keptBlobCount();

  [Exposed=Window]
  AccessibilityUpdateResult forceAccessibilityUpdate();

  // The number under which painting knows the scroll box of `node`.
  [Exposed=Window]
  unsigned long long scrollIdOf(Node node);

  // Take a scroll report from painting that names `scrollId`.
  [Exposed=Window]
  undefined reportScroll(unsigned long long scrollId);

  // Ask for `beforeunload` in the frames of other threads, as a process may at any time.
  [Exposed=Window]
  undefined fireBeforeUnloadInFrames();

  // How many Largest Contentful Paint candidates the document holds.
  [Exposed=Window]
  unsigned long lcpCandidateCount();
};

[Exposed=Window, Pref="dom_servo_helpers_enabled"]
interface LayoutResult {
    readonly attribute /* FrozenArray<DOMString> */ any phases;
    readonly attribute unsigned long rebuiltFragmentCount;
    readonly attribute unsigned long restyleFragmentCount;
    readonly attribute unsigned long onlyDescendantsChangedCount;
    readonly attribute unsigned long styledElementCount;

};

[Exposed=Window, Pref="dom_servo_helpers_enabled"]
interface AccessibilityUpdateResult {
    readonly attribute unsigned long nodesUpdatedFromDom;
    readonly attribute unsigned long nodesUpdatedFromTree;
    readonly attribute unsigned long nodesUpdatedBounds;
    readonly attribute unsigned long nodesInTreeUpdate;
};
