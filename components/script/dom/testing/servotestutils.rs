/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// check-tidy: no specs after this line

use backtrace::Backtrace;
use js::context::{JSContext, NoGC};
use layout_api::ReflowPhasesRun;
use script_bindings::codegen::GenericBindings::WindowBinding::WindowMethods;
use script_bindings::domstring::DOMString;
#[cfg(feature = "spidermonkey")]
use script_bindings::reflector::DomObject;
use script_bindings::root::DomRoot;
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_config::prefs;
use servo_constellation_traits::{ScriptToConstellationChan, ScriptToConstellationMessage};
use time::Duration;
use webrender_api::ExternalScrollId;

use crate::dom::bindings::codegen::Bindings::ServoTestUtilsBinding::ServoTestUtilsMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::cut_off_drawing_threads;
use crate::dom::dompoint::DOMPoint;
use crate::dom::globalscope::GlobalScope;
use crate::dom::layoutresult::LayoutResult;
use crate::dom::node::Node;
use crate::dom::types::{AccessibilityUpdateResult, WorkerGlobalScope};
use crate::event_loop::script_thread::ScriptThread;
use crate::navigation::state_no_sandboxing_flags;

pub(crate) struct ServoTestUtils;

impl ServoTestUtilsMethods<crate::DomTypeHolder> for ServoTestUtils {
    fn AdvanceClock(no_gc: &NoGC, global: &GlobalScope, ms: i32) {
        global
            .as_window()
            .advance_animation_clock(no_gc, Duration::milliseconds(ms as i64));
    }

    fn PendingRestyleCount(global: &GlobalScope) -> u32 {
        global.as_window().Document().pending_restyle_count() as u32
    }

    #[expect(unsafe_code)]
    fn CrashHard(_: &GlobalScope) {
        unsafe { std::ptr::null_mut::<i32>().write(42) }
    }

    fn ForceLayout(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<LayoutResult> {
        let document = global.as_window().Document();
        let (phases_run, statistics) = document.update_the_rendering(cx);
        document.send_rendering_epoch();

        let mut phases = Vec::new();
        if phases_run.contains(ReflowPhasesRun::RanLayout) {
            phases.push(DOMString::from_static("RanLayout"))
        }
        if phases_run.contains(ReflowPhasesRun::BuiltStackingContextTree) {
            phases.push(DOMString::from_static("BuiltStackingContextTree"))
        }
        if phases_run.contains(ReflowPhasesRun::UpdatedProperties) {
            phases.push(DOMString::from_static("UpdatedProperties"))
        }
        if phases_run.contains(ReflowPhasesRun::BuiltDisplayList) {
            phases.push(DOMString::from_static("BuiltDisplayList"))
        }
        if phases_run.contains(ReflowPhasesRun::UpdatedScrollNodeOffset) {
            phases.push(DOMString::from_static("UpdatedScrollNodeOffset"))
        }
        if phases_run.contains(ReflowPhasesRun::UpdatedImageData) {
            phases.push(DOMString::from_static("UpdatedImageData"))
        }
        if phases_run.contains(ReflowPhasesRun::UpdatedAccessibilityTree) {
            phases.push(DOMString::from_static("UpdatedAccessibilityTree"))
        }

        LayoutResult::new(
            cx,
            global,
            phases,
            statistics.rebuilt_fragment_count,
            statistics.restyle_fragment_count,
            statistics.only_descendants_changed_count,
            statistics.styled_element_count,
        )
    }

    fn LeftOutOfLastList(global: &GlobalScope) -> u32 {
        global.as_window().layout().left_out_of_last_list()
    }

    fn HighlightNode(global: &GlobalScope, node: Option<&Node>) {
        #[cfg(feature = "devtools")]
        global.as_window().Document().highlight_dom_node(node);
        #[cfg(not(feature = "devtools"))]
        let _ = (global, node);
    }

    fn Js_backtrace(_: &GlobalScope) {
        println!("Current JS stack:");
        let rust_stack = Backtrace::new();
        println!("Current Rust stack:\n{:?}", rust_stack);
    }

    fn KeptBlobCount(global: &GlobalScope) -> u32 {
        global.kept_blob_count() as u32
    }

    fn StateNoSandboxingFlags(_: &GlobalScope) {
        state_no_sandboxing_flags();
    }

    fn CutOffDrawingThreads(_: &GlobalScope) {
        cut_off_drawing_threads();
    }

    fn TurnOnServiceWorkersHere(_: &GlobalScope) {
        let mut preferences = prefs::get().clone();
        preferences.dom_serviceworker_enabled = true;
        prefs::set(preferences);
    }

    fn CollectAtEveryAllocation(_: &GlobalScope, on: bool) -> bool {
        #[cfg(not(feature = "spidermonkey"))]
        js::dom::collect_at_every_allocation(on);
        cfg!(not(feature = "spidermonkey")) && on
    }

    fn WindowProxyCount(_: &GlobalScope) -> u32 {
        ScriptThread::window_proxies().count() as u32
    }

    fn Panic(_: &GlobalScope) {
        panic!("explicit panic from script")
    }

    fn PanicWithAnUnfinishedObject(cx: &mut JSContext, global: &GlobalScope) {
        let point = DOMPoint::new(cx, global, 0., 0., 0., 0.);
        // As a `Wrap` that did not end leaves it: the JavaScript object holds the Rust object,
        // which does not hold the JavaScript object. On Boa there is no such state.
        #[cfg(feature = "spidermonkey")]
        point.reflector().rootable().set(std::ptr::null_mut());
        drop(point);
        panic!("explicit panic with an unfinished object")
    }

    fn PanicWhenTheWorkerEnds(global: &GlobalScope) {
        if let Some(worker) = global.downcast::<WorkerGlobalScope>() {
            worker.panic_at_the_end();
        }
    }

    fn PanickedRuntimes(_: &GlobalScope) -> DOMString {
        #[cfg(feature = "spidermonkey")]
        let (left, destroyed) = crate::engine::handle::runtimes_of_panicked_threads();
        #[cfg(not(feature = "spidermonkey"))]
        let (left, destroyed) = (0, 0);
        format!("{left},{destroyed}").into()
    }

    fn SpeakForAnotherPage(global: &GlobalScope, times: u32) {
        let another = ScriptToConstellationChan {
            sender: global.script_to_constellation_sender(),
            webview_id: TEST_WEBVIEW_ID,
            pipeline_id: TEST_PIPELINE_ID,
        };
        for _ in 0..times {
            let _ = another.send(ScriptToConstellationMessage::ActivateDocument);
        }
    }

    fn ScrollIdOf(_: &GlobalScope, node: &Node) -> u64 {
        node.to_opaque().0 as u64
    }

    fn ReportScroll(global: &GlobalScope, scroll_id: u64) {
        let window = global.as_window();
        let scroll_id = ExternalScrollId(scroll_id, window.pipeline_id().into());
        window
            .Document()
            .event_handler()
            .handle_embedder_scroll_event(scroll_id, false);
    }

    fn FireBeforeUnloadInFrames(global: &GlobalScope) {
        global
            .as_window()
            .send_to_constellation(ScriptToConstellationMessage::FireBeforeUnloadInFrames);
    }

    fn LcpCandidateCount(global: &GlobalScope) -> u32 {
        global.as_window().Document().lcp_candidate_count() as u32
    }

    fn EnsureAccessibilityActive(global: &GlobalScope) {
        let window = global.as_window();
        window.layout().set_accessibility_active(true, None);
    }

    fn ForceAccessibilityUpdate(
        cx: &mut JSContext,
        global: &GlobalScope,
    ) -> DomRoot<AccessibilityUpdateResult> {
        let window = global.as_window();
        window.layout().set_force_accessibility_update_if_active();
        let document = window.Document();
        let (_, statistics) = document.update_the_rendering(cx);
        document.send_rendering_epoch();

        AccessibilityUpdateResult::new(
            cx,
            global,
            statistics.nodes_updated_from_dom,
            statistics.nodes_updated_from_tree,
            statistics.nodes_updated_bounds,
            statistics.nodes_in_tree_update,
        )
    }
}
