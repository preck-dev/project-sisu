// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a content process may say to the constellation and to painting, one check to a test
//! (issue #396, F4 and F10 of `docs/design/process-broker.md`; checks 13 to 17).
//!
//! As for #95, each test names the function that its check is in, and each was shown to be needed
//! by taking that function out (section 4.1 of the design note).

use std::collections::HashSet;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use embedder_traits::{
    AnimationState, JSValue, JavaScriptEvaluationId, MOST_PDF_BYTES, PdfError, PdfRequestId,
    ViewportDetails,
};
use euclid::{Point2D, Rect, Size2D};
use ipc_channel::ipc::IpcReceiver;
use ipc_channel::{IpcError, TryRecvError};
use net_traits::request::{BodyChunkRequest, BodySource, RequestBody, UnreadableReport};
use paint_api::display_list::{MOST_PROPERTY_UPDATES, PropertyUpdate};
use paint_api::{
    ImageBundle, ImageUpdate, PaintMessage, PipelineExitSource, SerializableImageData,
    unused_font_instance_key, unused_font_key,
};
use preck_broker::constellation::{self, Named, Pages};
use preck_broker::{
    MOST_BLANK_PAGES, MOST_FONT_VARIATIONS, MOST_REFUSALS_IN_WINDOW, ProcessRecord, RELEASED_GRACE,
    paint,
};
use servo_base::Epoch;
use servo_base::generic_channel::{GenericSharedMemory, channel};
use servo_base::id::{
    BrowsingContextId, HistoryStateId, PainterId, PipelineId, PipelineNamespace,
    PipelineNamespaceId, ScriptEventLoopId, TEST_WEBVIEW_ID, WebViewId,
};
use servo_constellation_traits::{
    BroadcastChannelMsg, HistoryEntryKey, HistoryTraversalSource, IFrameLoadInfo,
    IFrameLoadInfoWithData, IFrameVisiblePart, KeyboardScroll, LoadData, LoadOrigin,
    NavigationHistoryBehavior, ScriptToConstellationMessage as M, SessionHistoryTraversalRequest,
    TraversalDirection,
};
// The list of public suffixes is read through the resource reader, as in the engine.
use servo_default_resources as _;
use servo_url::{ImmutableOrigin, MutableOrigin, ServoUrl};
use webrender_api::{
    ExternalImageData, ExternalImageId, ExternalImageType, FontInstanceKey, FontInstanceOptions,
    FontInstancePlatformOptions, FontKey, FontVariation, IdNamespace, ImageBufferKind,
    ImageDescriptor, ImageDescriptorFlags, ImageFormat, ImageKey, NativeFontHandle,
    PipelineId as WebRenderPipelineId,
};

/// The namespace of the numbers that the content process makes for itself.
const OWN_NAMESPACE: u32 = 9;

#[path = "support/never_ends.rs"]
mod never_ends;

fn url(text: &str) -> ServoUrl {
    ServoUrl::parse(text).expect("an address")
}

fn own() -> ServoUrl {
    url("http://www.own.example/page.html")
}

fn other() -> ServoUrl {
    url("https://shop.other.example/basket")
}

fn origin(url: &ServoUrl) -> ImmutableOrigin {
    url.origin()
}

fn pipeline(namespace: u32, index: u32) -> PipelineId {
    PipelineId {
        namespace_id: PipelineNamespaceId(namespace),
        index: servo_base::id::Index::new(index).expect("an index"),
    }
}

fn context(namespace: u32, index: u32) -> BrowsingContextId {
    BrowsingContextId {
        namespace_id: PipelineNamespaceId(namespace),
        index: servo_base::id::Index::new(index).expect("an index"),
    }
}

/// One content process that holds one page, and what is not its own.
struct World {
    record: Arc<ProcessRecord>,
    /// The web view of the page, and its painter's number.
    webview: WebViewId,
    /// The page that the constellation put into the process.
    page: PipelineId,
    /// A web view of another window, in another process, and a page of it.
    foreign_webview: WebViewId,
    foreign_page: PipelineId,
}

fn world() -> World {
    // The namespace of ids is one for each thread, and each test runs on a thread of its own: the
    // thread is the content process's, and makes numbers of its own.
    PipelineNamespace::install(PipelineNamespaceId(OWN_NAMESPACE));
    let record = ProcessRecord::quiet("test");
    record.set_own_namespace(PipelineNamespaceId(OWN_NAMESPACE));
    let webview = WebViewId::new(PainterId::from(IdNamespace(3)));
    let page = pipeline(1, 1);
    record.hold_url(&own());
    record.hold_pipeline(page, webview, &own());
    World {
        record,
        webview,
        page,
        foreign_webview: WebViewId::new(PainterId::from(IdNamespace(4))),
        foreign_page: pipeline(1, 500),
    }
}

fn load_of(url: ServoUrl, creator: Option<PipelineId>) -> LoadData {
    let mut load = LoadData::new_for_no_page(url);
    load.creator_pipeline_id = creator;
    load
}

fn iframe_load(
    parent: PipelineId,
    webview: WebViewId,
    new_pipeline: PipelineId,
    new_context: BrowsingContextId,
    at: ServoUrl,
) -> IFrameLoadInfoWithData {
    IFrameLoadInfoWithData {
        info: IFrameLoadInfo {
            parent_pipeline_id: parent,
            browsing_context_id: new_context,
            webview_id: webview,
            new_pipeline_id: new_pipeline,
            inherited_secure_context: None,
            history_handling: NavigationHistoryBehavior::Push,
            target_snapshot_params: Default::default(),
            name: None,
            frame_request: None,
        },
        load_data: load_of(at, Some(parent)),
        viewport_details: ViewportDetails::default(),
    }
}

fn says(world: &World, message: M) -> Result<(), String> {
    says_for(world, world.webview, world.page, message)
}

fn says_for(
    world: &World,
    webview: WebViewId,
    pipeline: PipelineId,
    message: M,
) -> Result<(), String> {
    constellation::check(&world.record, &(webview, pipeline, message))
        .map_err(|refused| format!("{}: {}", refused.message, refused.reason))
}

#[test]
fn check_13_a_message_for_a_page_that_the_first_process_did_not_put_in_the_process_is_refused() {
    // `constellation::check`, the first `if`.
    let world = world();
    let messages = || -> Vec<(&'static str, M)> {
        vec![
            ("TitleChanged", M::TitleChanged(world.page, "a".into())),
            ("SetFinalUrl", M::SetFinalUrl(own())),
            ("ActivateDocument", M::ActivateDocument),
            ("TopLevelHeadParsed", M::TopLevelHeadParsed),
            ("DiscardDocument", M::DiscardDocument { left: true }),
            ("DiscardLeftPage", M::DiscardLeftPage),
            ("FireBeforeUnloadInFrames", M::FireBeforeUnloadInFrames),
            ("PostRedirectedToGet", M::PostRedirectedToGet),
            ("ResendForm", M::ResendForm),
            ("PipelineExited", M::PipelineExited),
            ("TriggerGarbageCollection", M::TriggerGarbageCollection),
        ]
    };

    for (name, message) in messages() {
        assert_eq!(says(&world, message), Ok(()), "{name} for its own page");
    }

    // The page of another process, of the process's web view; the process's page, of another web
    // view; the page of another process, of its own web view.
    for (name, message) in messages() {
        let refused = says_for(&world, world.webview, world.foreign_page, message);
        assert!(
            refused.is_err(),
            "{name} for a page of another process: {refused:?}"
        );
    }
    for (name, message) in messages() {
        let refused = says_for(&world, world.foreign_webview, world.page, message);
        assert!(
            refused.is_err(),
            "{name} for a web view of another window: {refused:?}"
        );
    }

    // A page that the process made a number for (an iframe of its page) is its own, in its own
    // web view and in no other; a number in another namespace is not, whoever claims it.
    let made = PipelineId::new();
    assert_eq!(
        says_for(&world, world.webview, made, M::ActivateDocument),
        Ok(())
    );
    assert!(says_for(&world, world.foreign_webview, made, M::ActivateDocument).is_err());
    let not_made = pipeline(OWN_NAMESPACE + 1, 1);
    assert!(says_for(&world, world.webview, not_made, M::ActivateDocument).is_err());

    // A page that the constellation closed may still be named for a while (the process has not
    // heard), and is not another's.
    world.record.release_pipeline(world.page);
    assert_eq!(says(&world, M::PipelineExited), Ok(()));

    // A worker's global names its page's pipeline and no web view (the placeholder): the page is
    // all that counts. It is not a way to say another process's page.
    assert_eq!(
        says_for(
            &world,
            servo_base::id::TEST_WEBVIEW_ID,
            world.page,
            M::ActivateDocument
        ),
        Ok(())
    );
    assert!(
        says_for(
            &world,
            servo_base::id::TEST_WEBVIEW_ID,
            world.foreign_page,
            M::ActivateDocument
        )
        .is_err()
    );

    // The logger's messages are for no page.
    assert_eq!(
        says_for(
            &world,
            servo_base::id::TEST_WEBVIEW_ID,
            servo_base::id::TEST_PIPELINE_ID,
            M::LogEntry(
                None,
                None,
                servo_constellation_traits::LogEntry::Panic("a".into(), "b".into())
            ),
        ),
        Ok(())
    );
}

#[test]
fn check_14_a_page_that_a_message_gives_as_the_senders_own_is_the_senders() {
    // `constellation::own_pipeline`, `own_webview`, `load_data`.
    let world = world();
    let foreign = world.foreign_page;
    let (sender, _receiver) = channel().expect("a channel");

    assert_eq!(
        says(&world, M::TitleChanged(world.page, "own".into())),
        Ok(())
    );
    assert!(says(&world, M::TitleChanged(foreign, "not own".into())).is_err());

    let load = |creator| load_of(other(), creator);
    let behaviour = || NavigationHistoryBehavior::Push;
    assert_eq!(
        says(
            &world,
            M::LoadUrl(load(Some(world.page)), behaviour(), Default::default())
        ),
        Ok(())
    );
    assert!(
        says(
            &world,
            M::LoadUrl(load(Some(foreign)), behaviour(), Default::default())
        )
        .is_err(),
        "a navigation made in the name of another process's page"
    );

    let traverse = |webview| {
        M::TraverseHistory(SessionHistoryTraversalRequest::new(
            webview,
            TraversalDirection::Back(1),
            HistoryTraversalSource::Script,
        ))
    };
    assert_eq!(says(&world, traverse(world.webview)), Ok(()));
    assert!(says(&world, traverse(world.foreign_webview)).is_err());

    let post = |source, from: &ServoUrl| M::PostMessage {
        target: BrowsingContextId::from(world.webview),
        source,
        target_origin: None,
        source_origin: origin(from),
        data: Default::default(),
    };
    assert_eq!(says(&world, post(world.page, &own())), Ok(()));
    assert!(
        says(&world, post(foreign, &own())).is_err(),
        "a message in the name of another page"
    );
    assert!(
        says(&world, post(world.page, &other())).is_err(),
        "a message that says it comes from another site's origin"
    );

    // A message that the process forwards to a service worker: from its own page, in the name of
    // an origin of a site that it holds, for a scope of one.
    let forward = |page, from: &ServoUrl, scope: ServoUrl| {
        M::ForwardDOMMessage(
            servo_constellation_traits::DOMMessage {
                origin: origin(from),
                pipeline_id: page,
                data: Default::default(),
            },
            scope,
        )
    };
    assert_eq!(says(&world, forward(world.page, &own(), own())), Ok(()));
    assert!(says(&world, forward(foreign, &own(), own())).is_err());
    assert!(says(&world, forward(world.page, &other(), own())).is_err());
    assert!(says(&world, forward(world.page, &own(), other())).is_err());

    let auxiliary = |opener, webview| {
        M::CreateAuxiliaryWebView(
            servo_constellation_traits::AuxiliaryWebViewCreationRequest {
                load_data: load_of(other(), Some(opener)),
                opener_webview_id: webview,
                opener_pipeline_id: opener,
                noopener: false,
                name: None,
                response_sender: sender.clone(),
            },
        )
    };
    assert_eq!(says(&world, auxiliary(world.page, world.webview)), Ok(()));
    assert!(says(&world, auxiliary(foreign, world.webview)).is_err());
    assert!(says(&world, auxiliary(world.page, world.foreign_webview)).is_err());
}

#[test]
fn check_14_an_iframe_is_made_by_its_parent_with_numbers_of_the_processs_own() {
    // `constellation::iframe`.
    let world = world();
    let new_page = PipelineId::new();
    let new_context = BrowsingContextId::new();
    let blank = || url("about:blank");

    let made = |parent, webview, page, bc, at| {
        M::ScriptNewIFrame(iframe_load(parent, webview, page, bc, at))
    };
    assert_eq!(
        says(
            &world,
            made(world.page, world.webview, new_page, new_context, blank())
        ),
        Ok(())
    );
    // The parent is another process's page; the iframe is said to be in another window.
    assert!(
        says(
            &world,
            made(
                world.foreign_page,
                world.webview,
                new_page,
                new_context,
                blank()
            )
        )
        .is_err()
    );
    assert!(
        says(
            &world,
            made(
                world.page,
                world.foreign_webview,
                new_page,
                new_context,
                blank()
            )
        )
        .is_err()
    );
    // The page or the browsing context that is made is the constellation's or another process's
    // number: a process that names one of those would put a page in its place.
    assert!(
        says(
            &world,
            made(
                world.page,
                world.webview,
                world.foreign_page,
                new_context,
                blank()
            )
        )
        .is_err()
    );
    assert!(
        says(
            &world,
            made(world.page, world.webview, new_page, context(1, 77), blank())
        )
        .is_err()
    );
    // A new iframe is `about:blank`: the address of a page that it made is not for it to choose.
    assert!(
        says(
            &world,
            made(world.page, world.webview, new_page, new_context, other())
        )
        .is_err()
    );

    // An iframe that is loaded into: its browsing context is an old one (the constellation's
    // check), and the new page's number is the process's own.
    let loaded = |page| {
        M::ScriptLoadedURLInIFrame(iframe_load(
            world.page,
            world.webview,
            page,
            context(1, 77),
            other(),
        ))
    };
    assert_eq!(says(&world, loaded(PipelineId::new())), Ok(()));
    assert!(says(&world, loaded(world.foreign_page)).is_err());
}

/// The two messages that make a page in a frame of `world.page`: a new frame, and a load into one.
fn page_in_a_frame(world: &World, page: PipelineId, frame: BrowsingContextId) -> [M; 2] {
    let load = || iframe_load(world.page, world.webview, page, frame, url("about:blank"));
    [
        M::ScriptNewIFrame(load()),
        M::ScriptLoadedURLInIFrame(load()),
    ]
}

/// Whether the gate passes `message` on.
fn passes(world: &World, message: M) -> bool {
    constellation::rule(&world.record, (world.webview, world.page, message)).is_some()
}

#[test]
fn check_14_a_log_line_or_a_crash_names_only_the_senders_own_event_loop() {
    // `constellation::own_event_loop`, through the gate's `rule`.
    use servo_constellation_traits::LogEntry;
    let world = world();
    let own = ScriptEventLoopId::new();
    let another = ScriptEventLoopId::new();
    world.record.set_event_loop(own);
    let entries = || {
        [
            LogEntry::Panic("a".into(), "b".into()),
            LogEntry::Error("a".into()),
            LogEntry::Warn("a".into()),
        ]
    };
    let logs = |named, entry| {
        let message = M::LogEntry(named, None, entry);
        constellation::rule(
            &world.record,
            (
                servo_base::id::TEST_WEBVIEW_ID,
                servo_base::id::TEST_PIPELINE_ID,
                message,
            ),
        )
        .is_some()
    };

    for entry in entries() {
        assert!(logs(Some(own), entry), "its own event loop");
    }
    for entry in entries() {
        assert!(logs(None, entry), "a thread with no number");
    }
    assert_eq!(world.record.refused(), 0);
    for entry in entries() {
        assert!(!logs(Some(another), entry), "another event loop");
    }
    assert_eq!(world.record.refused(), 3);
}

#[test]
fn check_14_the_number_of_a_page_in_a_frame_is_used_once() {
    // `ProcessRecord::is_new_frame_page`, `note_frame_page`.
    let world = world();
    // Neither message may use the number of `page`, which is counted each time.
    let refuses_both = |page| {
        for message in page_in_a_frame(&world, page, BrowsingContextId::new()) {
            let before = world.record.refused();
            let text = format!("{message:?}");
            assert!(!passes(&world, message), "{text}");
            assert_eq!(world.record.refused(), before + 1, "{text}");
        }
    };

    // Each message uses the number that it names, also before the constellation hears of it.
    let first = PipelineId::new();
    let [new_frame, _] = page_in_a_frame(&world, first, BrowsingContextId::new());
    assert!(passes(&world, new_frame));
    assert_eq!(world.record.refused(), 0);
    refuses_both(first);
    let second = PipelineId::new();
    let [_, loaded] = page_in_a_frame(&world, second, BrowsingContextId::new());
    assert!(passes(&world, loaded));
    refuses_both(second);

    // While the page is there, and long after it.
    for page in [first, second] {
        world.record.hold_pipeline(page, world.webview, &own());
        refuses_both(page);
        let long_ago = Instant::now() - RELEASED_GRACE * 2;
        world.record.release_pipeline_at(page, long_ago);
        refuses_both(page);
    }
}

#[test]
fn check_14_the_number_of_a_new_frame_is_used_once() {
    // `ProcessRecord::is_new_frame`.
    let world = world();
    let frame = BrowsingContextId::new();
    let [new_frame, _] = page_in_a_frame(&world, PipelineId::new(), frame);
    assert!(passes(&world, new_frame));
    // Pages may be loaded into it again and again.
    for _ in 0..3 {
        let [_, loaded] = page_in_a_frame(&world, PipelineId::new(), frame);
        assert!(passes(&world, loaded));
    }
    assert_eq!(world.record.refused(), 0);
    let [again, _] = page_in_a_frame(&world, PipelineId::new(), frame);
    assert!(!passes(&world, again));
    assert_eq!(world.record.refused(), 1);
}

/// More frames than the record keeps numbers that were given away (4,096).
#[test]
fn check_14_a_page_may_make_many_frames_and_no_number_comes_back() {
    let world = world();
    let mut given_away = Vec::new();
    for round in 0..5000 {
        let frame = BrowsingContextId::new();
        let blank = PipelineId::new();
        let [new_frame, _] = page_in_a_frame(&world, blank, frame);
        assert!(passes(&world, new_frame), "frame {round}");
        world.record.hold_pipeline(blank, world.webview, &own());
        // The page that is then loaded into the frame is put into another process.
        let elsewhere = PipelineId::new();
        let [_, loaded] = page_in_a_frame(&world, elsewhere, frame);
        assert!(passes(&world, loaded), "frame {round}");
        world.record.give_away_pipeline(elsewhere);
        given_away.push(elsewhere);
        world.record.release_pipeline(blank);
    }
    assert_eq!(world.record.refused(), 0);

    // The first was given away longest ago, the last just now.
    for page in [given_away[0], given_away[4999]] {
        for message in page_in_a_frame(&world, page, BrowsingContextId::new()) {
            assert!(!passes(&world, message), "{page:?}");
        }
    }
    assert_eq!(world.record.refused(), 4);
}

/// Pages that live long beside more frames than the record lists as given away (4,096): they are
/// never refused, and the pages that were put into other processes stay those processes'.
#[test]
fn check_13_a_page_that_lives_long_beside_thousands_of_given_away_ones_is_not_refused() {
    // `ProcessRecord::give_away_pipeline`, `made_number`.
    let world = world();
    let speaks = |page: PipelineId| {
        let says = |message: M| says_for(&world, world.webview, page, message);
        let update = PaintMessage::UpdateEpoch {
            webview_id: world.webview,
            pipeline_id: page,
            epoch: Epoch(1),
        };
        [
            says(M::ActivateDocument),
            says(M::PipelineExited),
            says(M::TitleChanged(page, "a".into())),
            painting(&world, update),
        ]
    };
    let allowed = || [Ok(()), Ok(()), Ok(()), Ok(())];

    // A frame of the page's own site, made before all others, and there until the end.
    let old_frame = PipelineId::new();
    let [new_frame, _] = page_in_a_frame(&world, old_frame, BrowsingContextId::new());
    assert!(passes(&world, new_frame));
    world
        .record
        .hold_pipeline_as(old_frame, world.webview, &own(), true, true);

    let mut given_away = Vec::new();
    for round in 0..5000 {
        let elsewhere = PipelineId::new();
        // It speaks before the constellation has put it anywhere.
        assert_eq!(speaks(elsewhere), allowed(), "new page {round}");
        let [_, loaded] = page_in_a_frame(&world, elsewhere, BrowsingContextId::new());
        assert!(passes(&world, loaded), "new page {round}");
        world.record.give_away_pipeline(elsewhere);
        given_away.push(elsewhere);
        assert_eq!(speaks(old_frame), allowed(), "the frame, round {round}");
        assert_eq!(speaks(world.page), allowed(), "the page, round {round}");
    }
    assert_eq!(world.record.refused(), 0);

    // The first ones, the last that the list has no room for, the next, and the last of all.
    for at in [0, 1, 903, 904, 4999] {
        let said = speaks(given_away[at]);
        assert!(said.iter().all(Result::is_err), "page {at}: {said:?}");
    }
}

/// Two pages that the process had and the constellation closed longer ago than the grace (the
/// process made the number of the first, the constellation that of the second), and a page that was
/// put into another process. That one is not in the record's list any more, and it was made after
/// the first.
fn closed_and_given_away(world: &World) -> ([PipelineId; 2], PipelineId) {
    let closed = [PipelineId::new(), pipeline(1, 2)];
    let given_away = PipelineId::new();
    world.record.give_away_pipeline(given_away);
    for _ in 0..4096 {
        world.record.give_away_pipeline(PipelineId::new());
    }
    for page in closed {
        world
            .record
            .hold_pipeline_as(page, world.webview, &own(), true, true);
        let long_ago = Instant::now() - RELEASED_GRACE * 2;
        world.record.release_pipeline_at(page, long_ago);
    }
    (closed, given_away)
}

/// What a process says to the constellation for a page that was closed is refused and does not end
/// the process. What it says for a page that was put into another process does.
#[test]
fn check_50_a_page_that_has_closed_does_not_end_its_process() {
    // `ProcessRecord::has_gone_from`; `ProcessRecord::has_gone`.
    let world = world();
    let record = &world.record;
    let (closed, given_away) = closed_and_given_away(&world);
    let refused = |page| {
        let message = (world.webview, page, M::TitleChanged(page, "a".into()));
        assert!(constellation::rule(record, message).is_none());
    };

    for page in closed {
        never_ends::never_ends(record, || refused(page));
    }
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        refused(given_away);
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());
}

/// The same for painting, which is told of a page by its pipeline or by WebRender's two numbers.
#[test]
fn check_50_a_page_that_has_closed_and_still_paints_does_not_end_its_process() {
    // `paint::pipeline`, `paint::numbered_pipeline`; `ProcessRecord::has_gone_numbered_from`.
    let messages: [fn(WebViewId, PipelineId) -> PaintMessage; 2] = [
        |view, page| PaintMessage::PipelineExited(view, page, PipelineExitSource::Script),
        |view, page| PaintMessage::SendInitialTransaction(view, page.into()),
    ];
    let world = world();
    let record = &world.record;
    let (closed, given_away) = closed_and_given_away(&world);

    for message in messages {
        for page in closed {
            never_ends::never_ends(record, || {
                assert!(paint::rule(record, message(world.webview, page)).is_none());
            });
        }
        let refused = paint::check(record, &message(world.webview, given_away))
            .expect_err("a page of another process");
        assert!(refused.counts, "{}", refused.message);
    }
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        assert!(paint::rule(record, messages[0](world.webview, given_away)).is_none());
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());
}

/// Issue #1425: a frame of the same site has a number that the process made. When it has closed and
/// the process has no page left in its window, what still comes for it is refused at both gates and
/// does not end the process. What names a number there that was never a page does.
#[test]
fn check_50_a_closed_frame_with_a_number_of_the_process_does_not_end_it() {
    // `ProcessRecord::has_gone`.
    let world = world();
    let record = &world.record;
    let window = WebViewId::new(PainterId::from(IdNamespace(3)));
    let (frame, never_a_page) = (PipelineId::new(), PipelineId::new());
    record.hold_pipeline_as(frame, window, &own(), true, true);
    record.release_pipeline_at(frame, Instant::now() - RELEASED_GRACE * 2);

    let title = |page| {
        let message = (window, page, M::TitleChanged(page, "a".into()));
        assert!(constellation::rule(record, message).is_none());
    };
    let exited = |page| PaintMessage::PipelineExited(window, page, PipelineExitSource::Script);
    let first_list = |page: PipelineId| PaintMessage::SendInitialTransaction(window, page.into());
    never_ends::never_ends(record, || title(frame));
    never_ends::never_ends(record, || {
        assert!(paint::rule(record, exited(frame)).is_none());
    });
    never_ends::never_ends(record, || {
        assert!(paint::rule(record, first_list(frame)).is_none());
    });

    for message in [exited(never_a_page), first_list(never_a_page)] {
        let refused = paint::check(record, &message).expect_err("a number that was never a page");
        assert!(refused.counts, "{}", refused.message);
    }
    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        title(never_a_page);
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());
}

/// Issue #1489: what names a page that has closed is left out of the count only for the window
/// that the page was in, which is the one that an honest process names. Another window counts,
/// whether it was never the process's or still holds a page of it.
#[test]
fn check_50_a_closed_page_with_a_window_that_was_never_the_processs_counts() {
    // `ProcessRecord::has_gone_from`, `has_gone_numbered_from`.
    let world = world();
    let record = &world.record;
    let (closed, _) = closed_and_given_away(&world);
    let title = |webview, page| (webview, page, M::TitleChanged(page, "a".into()));
    let counts_at_both_gates = |webview, page: PipelineId| {
        let to_painting = [
            PaintMessage::PipelineExited(webview, page, PipelineExitSource::Script),
            PaintMessage::SendInitialTransaction(webview, page.into()),
        ];
        let said = constellation::check(record, &title(webview, page)).expect_err("a closed page");
        let mut counts = vec![said.counts];
        for message in &to_painting {
            counts.push(
                paint::check(record, message)
                    .expect_err("a closed page")
                    .counts,
            );
        }
        counts
    };

    for page in closed {
        assert_eq!(counts_at_both_gates(world.foreign_webview, page), [true; 3]);
        // The placeholder is no window of the process's: every worker names its own window.
        assert_eq!(counts_at_both_gates(TEST_WEBVIEW_ID, page), [true; 3]);
        // The page's own window.
        assert_eq!(counts_at_both_gates(world.webview, page), [false; 3]);
    }

    // A window whose only page has closed, and which more windows have followed than the record
    // keeps in its list of them: the page's own window is known for as long as the page is.
    let long_ago = Instant::now() - RELEASED_GRACE * 2;
    let window = || WebViewId::new(PainterId::from(IdNamespace(3)));
    let (first_window, first) = (window(), pipeline(1, 1000));
    record.hold_pipeline(first, first_window, &own());
    record.release_pipeline_at(first, long_ago);
    assert_eq!(counts_at_both_gates(first_window, first), [false; 3]);
    // A window that holds another page of the process is not the one that this page was in.
    assert!(record.holds_webview(world.webview));
    assert_eq!(counts_at_both_gates(world.webview, first), [true; 3]);
    for index in 1001..2100 {
        let page = pipeline(1, index);
        record.hold_pipeline(page, window(), &own());
        record.release_pipeline_at(page, long_ago);
    }
    assert!(!record.has_held_webview(first_window));
    assert_eq!(counts_at_both_gates(first_window, first), [false; 3]);

    for _ in 0..MOST_REFUSALS_IN_WINDOW {
        let message = title(world.foreign_webview, closed[0]);
        assert!(constellation::rule(record, message).is_none());
    }
    assert!(record.why_to_end(Duration::from_secs(60)).is_some());
}

/// A page that is there (also one that was closed and is there again), or that was just let go,
/// has not gone: to name it with a window of another process counts.
#[test]
fn check_50_a_page_that_is_there_or_was_just_let_go_has_not_gone() {
    // `ProcessRecord::has_gone`.
    let world = world();
    let record = &world.record;
    let (again, just_closed) = (PipelineId::new(), PipelineId::new());
    record.hold_pipeline_as(again, world.webview, &own(), true, true);
    record.release_pipeline_at(again, Instant::now() - RELEASED_GRACE * 2);
    record.hold_pipeline_as(again, world.webview, &own(), true, true);
    record.hold_pipeline_as(just_closed, world.webview, &own(), true, true);
    record.release_pipeline(just_closed);

    for page in [world.page, again, just_closed] {
        let message =
            PaintMessage::PipelineExited(world.foreign_webview, page, PipelineExitSource::Script);
        let refused = paint::check(record, &message).expect_err("a window of another process");
        assert!(refused.counts, "{page:?}");
    }
}

#[test]
fn check_15_an_address_or_an_origin_that_a_message_names_is_of_a_site_the_process_holds() {
    // `constellation::address_of_a_held_site`, `origin_of_a_held_site`.
    let world = world();
    let state = HistoryStateId::new();
    let routers = servo_base::id::BroadcastChannelRouterId::new();

    for (name, same, foreign) in [
        (
            "PushHistoryState",
            M::PushHistoryState(state, own(), own(), HistoryEntryKey::new()),
            M::PushHistoryState(state, other(), own(), HistoryEntryKey::new()),
        ),
        (
            "ReplaceHistoryState",
            M::ReplaceHistoryState(state, own()),
            M::ReplaceHistoryState(state, other()),
        ),
        (
            "NavigatedToFragment",
            M::NavigatedToFragment(own(), NavigationHistoryBehavior::Push, own(), None),
            M::NavigatedToFragment(other(), NavigationHistoryBehavior::Push, own(), None),
        ),
        (
            "NewBroadcastChannelNameInRouter",
            M::NewBroadcastChannelNameInRouter(routers, "x".into(), origin(&own())),
            M::NewBroadcastChannelNameInRouter(routers, "x".into(), origin(&other())),
        ),
        (
            "RemoveBroadcastChannelRouter",
            M::RemoveBroadcastChannelRouter(routers, origin(&own())),
            M::RemoveBroadcastChannelRouter(routers, origin(&other())),
        ),
    ] {
        assert_eq!(says(&world, same), Ok(()), "{name} for its own site");
        assert!(says(&world, foreign).is_err(), "{name} for another site");
    }
}

/// The constellation compares the origin that a page names for a broadcast channel with the one of
/// the page's present address (#2031), so a page that wants to claim another needs that address
/// first.
fn a_broadcast_as(claimed: &ServoUrl) -> M {
    M::ScheduleBroadcast(
        servo_base::id::BroadcastChannelRouterId::new(),
        BroadcastChannelMsg {
            origin: origin(claimed),
            channel_name: "x".into(),
            data: Default::default(),
        },
    )
}

/// Two other origins of the site of [`own`]. A claim of theirs is the constellation's to refuse:
/// the process holds their site.
fn other_origins_of_the_site() -> [ServoUrl; 2] {
    [
        url("http://login.own.example/page.html"),
        url("https://www.own.example/page.html"),
    ]
}

#[test]
fn check_15_a_page_cannot_claim_another_origin_through_an_address_of_its_history() {
    // `constellation::history_address`, `origin_of_a_held_site`.
    let world = world();
    let state = HistoryStateId::new();
    assert_eq!(says(&world, a_broadcast_as(&own())), Ok(()));
    assert!(says(&world, a_broadcast_as(&other())).is_err());

    let [login, secure] = other_origins_of_the_site();
    for claimed in [other(), login, secure] {
        for (name, message) in [
            (
                "PushHistoryState",
                M::PushHistoryState(state, claimed.clone(), own(), HistoryEntryKey::new()),
            ),
            (
                "ReplaceHistoryState",
                M::ReplaceHistoryState(state, claimed.clone()),
            ),
            (
                "NavigatedToFragment",
                M::NavigatedToFragment(
                    claimed.clone(),
                    NavigationHistoryBehavior::Push,
                    own(),
                    None,
                ),
            ),
        ] {
            assert!(says(&world, message).is_err(), "{name} to {claimed}");
        }
    }
}

#[test]
fn check_16_a_page_cannot_claim_another_origin_through_its_final_address() {
    // `constellation::check`, the arm of `SetFinalUrl`.
    let world = world();
    let [login, secure] = other_origins_of_the_site();
    // At the last two a page has the origin of the page that started its load.
    let blank = [url("about:blank"), url("about:srcdoc")];
    for claimed in [other(), login, secure].into_iter().chain(blank) {
        assert!(
            says(&world, M::SetFinalUrl(claimed.clone())).is_err(),
            "{claimed}"
        );
    }
}

/// The origin that a page says is its own, which the constellation tells to the pages below it,
/// is of a site that the process holds, or opaque, or, for an `about:blank` page, the one that
/// the constellation named as its initiator (a page of another process navigated it).
#[test]
fn check_15_the_origin_that_a_page_says_is_its_own_is_of_a_site_the_process_holds() {
    let world = world();
    let said = |origin_of: ImmutableOrigin| {
        M::SetDocumentOriginDetails(MutableOrigin::new(origin_of).snapshot(), Vec::new())
    };

    assert_eq!(says(&world, said(origin(&own()))), Ok(()));
    assert_eq!(says(&world, said(ImmutableOrigin::new_opaque())), Ok(()));
    assert!(says(&world, said(origin(&other()))).is_err());

    let blank = url("about:blank");
    // Named for another page: still not this one's.
    world
        .record
        .name_initiator(pipeline(1, 2), &blank, &origin(&other()));
    assert!(says(&world, said(origin(&other()))).is_err());

    // Named for this page, which is not at `about:blank`.
    world
        .record
        .name_initiator(world.page, &own(), &origin(&other()));
    assert!(says(&world, said(origin(&other()))).is_err());

    world
        .record
        .name_initiator(world.page, &blank, &origin(&other()));
    assert_eq!(says(&world, said(origin(&other()))), Ok(()));
}

/// The origin that a load names as its initiator is of a site that the sender holds
/// (`constellation::load_data`, issue #408). The constellation passes it on to the process that
/// runs the new page, which makes the navigation's request for it (check 7); the sender must not
/// be able to name another site's.
#[test]
fn check_15_the_initiator_that_a_load_names_is_of_a_site_the_process_holds() {
    let world = world();
    let (sender, _receiver) = channel().expect("a channel");
    let initiated_by = |origin_of: ImmutableOrigin| {
        let mut load = load_of(other(), Some(world.page));
        load.load_origin = LoadOrigin::Script(MutableOrigin::new(origin_of).snapshot());
        load
    };
    let iframe_loaded_by = |origin_of: ImmutableOrigin| {
        let mut loaded = iframe_load(
            world.page,
            world.webview,
            PipelineId::new(),
            context(1, 77),
            other(),
        );
        loaded.load_data = initiated_by(origin_of);
        loaded
    };
    let loads_by = |origin_of: ImmutableOrigin| {
        [
            (
                "LoadUrl",
                M::LoadUrl(
                    initiated_by(origin_of.clone()),
                    NavigationHistoryBehavior::Push,
                    Default::default(),
                ),
            ),
            (
                "ScriptLoadedURLInIFrame",
                M::ScriptLoadedURLInIFrame(iframe_loaded_by(origin_of.clone())),
            ),
            (
                "CreateAuxiliaryWebView",
                M::CreateAuxiliaryWebView(
                    servo_constellation_traits::AuxiliaryWebViewCreationRequest {
                        load_data: initiated_by(origin_of),
                        opener_webview_id: world.webview,
                        opener_pipeline_id: world.page,
                        noopener: false,
                        name: None,
                        response_sender: sender.clone(),
                    },
                ),
            ),
        ]
    };

    // The page that the process holds is the initiator of a load that it makes; so is a page
    // with no origin, which is also what a process names for a load that no page made.
    for (name, message) in loads_by(origin(&own())) {
        assert_eq!(says(&world, message), Ok(()), "{name} by its own site");
    }
    for (name, message) in loads_by(ImmutableOrigin::new_opaque()) {
        assert_eq!(says(&world, message), Ok(()), "{name} by an opaque origin");
    }
    // Another site's origin is not the sender's to name.
    for (name, message) in loads_by(origin(&other())) {
        let refused = says(&world, message)
            .expect_err(&format!("{name} that names another site as its initiator"));
        assert!(
            refused.contains("whose site it does not hold"),
            "{name}: {refused}"
        );
    }
}

/// The four messages that carry a load, each with the load at `at` after `change`. A new iframe
/// is an `about:blank` one, whatever `at` is; it is the last of the four.
fn loads_with(
    world: &World,
    at: ServoUrl,
    change: impl Fn(&mut LoadData),
) -> [(&'static str, M); 4] {
    let (sender, _receiver) = channel().expect("a channel");
    let load = || {
        let mut load = load_of(at.clone(), Some(world.page));
        change(&mut load);
        load
    };
    let iframe = |url: ServoUrl, context: BrowsingContextId| {
        let mut loaded = iframe_load(world.page, world.webview, PipelineId::new(), context, url);
        change(&mut loaded.load_data);
        loaded
    };
    [
        (
            "LoadUrl",
            M::LoadUrl(load(), NavigationHistoryBehavior::Push, Default::default()),
        ),
        (
            "ScriptLoadedURLInIFrame",
            M::ScriptLoadedURLInIFrame(iframe(at.clone(), context(1, 77))),
        ),
        (
            "CreateAuxiliaryWebView",
            M::CreateAuxiliaryWebView(
                servo_constellation_traits::AuxiliaryWebViewCreationRequest {
                    load_data: load(),
                    opener_webview_id: world.webview,
                    opener_pipeline_id: world.page,
                    noopener: false,
                    name: None,
                    response_sender: sender,
                },
            ),
        ),
        (
            "ScriptNewIFrame",
            M::ScriptNewIFrame(iframe(url("about:blank"), BrowsingContextId::new())),
        ),
    ]
}

fn is_refused_for(world: &World, name: &str, message: M, said: &str) {
    let refused = says(world, message).expect_err(&format!("{name}: {said}"));
    assert!(refused.contains(said), "{name}: {refused}");
}

/// The kinds of origin that are not a page's (`constellation::load_data`, issue #1138): the
/// constellation's own loads and WebDriver's. Neither is in a content process.
fn a_load_that_says_its_origin_is(kind: LoadOrigin, said: &str) {
    let world = world();
    for (name, message) in loads_with(&world, own(), |load| load.load_origin = kind.clone()) {
        is_refused_for(&world, name, message, said);
    }
}

#[test]
fn check_15_a_load_that_a_content_process_says_is_the_first_processs_own_is_refused() {
    a_load_that_says_its_origin_is(
        LoadOrigin::Constellation,
        "the first process started the load",
    );
}

#[test]
fn check_15_a_load_that_a_content_process_says_is_webdrivers_is_refused() {
    a_load_that_says_its_origin_is(LoadOrigin::WebDriver, "WebDriver started the load");
}

#[test]
fn check_15_a_content_process_does_not_give_a_load_after_a_crash() {
    let world = world();
    let kept =
        |load: &mut LoadData| load.before_crash = Some(Box::new(LoadData::new_for_no_page(own())));
    for (name, message) in loads_with(&world, own(), kept) {
        is_refused_for(&world, name, message, "to bring back after a crash");
    }
}

#[test]
fn check_15_only_an_about_blank_load_is_called_the_initial_one() {
    let world = world();
    let initial = |load: &mut LoadData| load.is_initial_about_blank = true;
    for (name, message) in loads_with(&world, url("about:blank"), initial) {
        assert_eq!(says(&world, message), Ok(()), "{name}");
    }
    // Not the new iframe: it is at `about:blank`.
    for (name, message) in loads_with(&world, own(), initial).into_iter().take(3) {
        is_refused_for(&world, name, message, "the initial about:blank");
    }
}

#[test]
fn check_15_only_a_load_that_the_constellation_asked_about_is_answered_and_once() {
    // `constellation::asked_frame_load`, and `use_up_frame_load` in `rule`.
    let world = world();
    let frame = context(1, 77);
    let answer = |context: BrowsingContextId, request: Option<u64>| {
        let mut loaded = iframe_load(world.page, world.webview, PipelineId::new(), context, own());
        loaded.info.frame_request = request;
        M::ScriptLoadedURLInIFrame(loaded)
    };
    let passes = |message: M| {
        constellation::rule(&world.record, (world.webview, world.page, message)).is_some()
    };

    // A load that the page makes itself answers no question.
    assert!(passes(answer(frame, None)));
    assert!(!passes(answer(frame, Some(7))), "nobody asked");
    assert_eq!(world.record.refused(), 1);

    world.record.expect_frame_load(frame, 7);
    assert!(!passes(answer(frame, Some(8))), "another number");
    assert!(!passes(answer(context(1, 78), Some(7))), "another frame");
    assert_eq!(world.record.refused(), 3);

    // The question gives the parent no name to load in: an answer that names another site as
    // the initiator is refused as any other load, and does not use the question up.
    let mut named = answer(frame, Some(7));
    if let M::ScriptLoadedURLInIFrame(loaded) = &mut named {
        loaded.load_data.load_origin =
            LoadOrigin::Script(MutableOrigin::new(origin(&other())).snapshot());
    }
    assert!(!passes(named));
    assert_eq!(world.record.refused(), 4);

    assert!(passes(answer(frame, Some(7))));
    assert!(!passes(answer(frame, Some(7))), "answered already");
    assert_eq!(world.record.refused(), 5);
}

#[test]
fn check_15_a_frame_that_asks_often_costs_no_answer_of_its_parent() {
    // `ProcessRecord::expect_frame_load`: the parent answers nothing while one frame goes on
    // asking, and then answers in order.
    let world = world();
    let (other_frame, frame) = (context(1, 78), context(1, 77));
    let passes = |context: BrowsingContextId, request: u64| {
        let mut loaded = iframe_load(world.page, world.webview, PipelineId::new(), context, own());
        loaded.info.frame_request = Some(request);
        let message = M::ScriptLoadedURLInIFrame(loaded);
        constellation::rule(&world.record, (world.webview, world.page, message)).is_some()
    };

    world.record.expect_frame_load(other_frame, 1);
    let last = 3000;
    for request in 2..=last {
        world.record.expect_frame_load(frame, request);
    }
    assert!(passes(other_frame, 1), "asked before all of the other's");
    for request in 2..=last {
        assert!(passes(frame, request), "answer {request}");
    }
    assert_eq!(world.record.refused(), 0);
    assert!(!passes(frame, last), "answered already");
    assert!(!passes(other_frame, 1), "answered already");

    // Also while a newer question of the same iframe is open.
    world.record.expect_frame_load(frame, last + 1);
    world.record.expect_frame_load(frame, last + 2);
    assert!(passes(frame, last + 1));
    assert!(!passes(frame, last + 1), "answered already");
    assert!(passes(frame, last + 2));
    assert_eq!(world.record.refused(), 3);
}

/// The record keeps the questions of 1,024 iframes. A page may have more that all ask.
#[test]
fn check_50_a_page_with_very_many_frames_that_ask_does_not_end_its_process() {
    // `constellation::asked_frame_load`.
    let world = world();
    let frames = 4000;
    for index in 0..frames {
        let frame = context(1, 1000 + index);
        world.record.expect_frame_load(frame, u64::from(index) + 1);
    }
    let answer = |index: u32| {
        let frame = context(1, 1000 + index);
        let new_page = PipelineId::new();
        let mut loaded = iframe_load(world.page, world.webview, new_page, frame, own());
        loaded.info.frame_request = Some(u64::from(index) + 1);
        M::ScriptLoadedURLInIFrame(loaded)
    };
    // The parent answers in order, and the oldest questions are forgotten.
    let mut index = 0;
    never_ends::never_ends(&world.record, || {
        assert!(!passes(&world, answer(index)), "answer {index}");
        index += 1;
    });
    assert!(passes(&world, answer(frames - 1)));
}

#[test]
fn check_16_the_final_address_of_a_page_is_not_the_processs_to_say() {
    // `constellation::check`, the arm of `SetFinalUrl` (F10); `ProcessRecord::may_be_final_url_of`.
    let world = world();

    // The address that the constellation put the page at (a fragment is not part of what the
    // network fetches).
    assert_eq!(says(&world, M::SetFinalUrl(own())), Ok(()));
    assert_eq!(
        says(
            &world,
            M::SetFinalUrl(url("http://www.own.example/page.html#top"))
        ),
        Ok(())
    );

    // An address that the process chose is not believed, though it is the address of a site that
    // the process holds, and though the same process holds the page whose address it is.
    let elsewhere = url("http://www.own.example/another.html");
    assert!(says(&world, M::SetFinalUrl(elsewhere.clone())).is_err());
    assert!(says(&world, M::SetFinalUrl(other())).is_err());

    // The network's answer to the page's navigation names it: after that it is believed, for
    // that page.
    world
        .record
        .hold_answer_for_pipeline(world.page, &elsewhere);
    assert_eq!(says(&world, M::SetFinalUrl(elsewhere.clone())), Ok(()));
    let second = pipeline(1, 2);
    world.record.hold_pipeline(second, world.webview, &own());
    assert!(
        says_for(&world, world.webview, second, M::SetFinalUrl(elsewhere)).is_err(),
        "the answer to one page's navigation is not the answer to another's"
    );
    // A page that the constellation did not put in the process has no final address of its own to
    // say, though the process made the number.
    let made = PipelineId::new();
    assert!(says_for(&world, world.webview, made, M::SetFinalUrl(own())).is_err());
}

/// A navigation of `pipeline` to `at`, as the engine makes it (the redirect mode is `manual`),
/// in front of the network, with what answers it.
fn a_navigation_of(
    world: &World,
    pipeline: PipelineId,
    at: ServoUrl,
) -> (
    net_traits::CoreResourceMsg,
    std::sync::mpsc::Receiver<net_traits::FetchResponseMsg>,
) {
    let (answered, received) = std::sync::mpsc::channel::<net_traits::FetchResponseMsg>();
    let callback = servo_base::generic_channel::GenericCallback::new(move |message| {
        if let Ok(message) = message {
            let _ = answered.send(message);
        }
    })
    .expect("a callback");
    let message = net_traits::CoreResourceMsg::Fetch(
        net_traits::request::RequestBuilder::new(
            Some(world.webview),
            net_traits::blob_url_store::UrlWithBlobClaim::for_url(at).expect("not a blob"),
            net_traits::request::Referrer::NoReferrer,
        )
        .origin(origin(&own()))
        .mode(net_traits::request::RequestMode::Navigate)
        .pipeline_id(Some(pipeline))
        .redirect_mode(net_traits::request::RedirectMode::Manual),
        net_traits::FetchChannels::ResponseMsg(callback),
    );
    (message, received)
}

/// The network answers a navigation that the first process passed on: the response at `at`
/// (`final_url`), and a redirect to `to`, if it sends one. Waits until the first process has
/// noted the answer, which its router thread does.
fn the_network_answers(
    world: &World,
    passed: net_traits::CoreResourceMsg,
    pipeline: PipelineId,
    at: &ServoUrl,
    to: Option<&ServoUrl>,
) {
    let net_traits::CoreResourceMsg::Fetch(_, net_traits::FetchChannels::ResponseMsg(network)) =
        passed
    else {
        panic!("a navigation is passed on as it is");
    };
    let id = net_traits::request::RequestId::default();
    let mut metadata = net_traits::Metadata::default(at.clone());
    metadata.location_url = to.map(|to| Ok(to.clone()));
    network
        .send(net_traits::FetchResponseMsg::ProcessResponse(
            id,
            Ok(net_traits::FetchMetadata::Unfiltered(metadata)),
        ))
        .expect("the first process is listening");
    // The answer is passed on by a router thread of the first process: wait for it to be noted.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !world.record.may_be_final_url_of(pipeline, at) && std::time::Instant::now() < deadline {
        thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The first process in front of the network: the constellation names the page's address for
/// `pipeline`, the page navigates to it, and the network answers with `final_url` (which is where
/// `ProcessRecord::hold_answer_for_pipeline` is called from).
fn the_network_answers_a_navigation_of(world: &World, pipeline: PipelineId, final_url: ServoUrl) {
    world.record.name_page(pipeline, &own());
    let (message, _received) = a_navigation_of(world, pipeline, own());
    let passed = preck_broker::resource::rule(&world.record, message).expect("passed on");
    the_network_answers(world, passed, pipeline, &final_url, None);
}

#[test]
fn check_16_the_networks_answer_to_a_navigation_is_where_a_page_was_redirected() {
    // `resource::note_answer` and `ProcessRecord::hold_answer_for_pipeline`.
    let world = world();
    let elsewhere = url("http://www.own.example/another.html");
    assert!(says(&world, M::SetFinalUrl(elsewhere.clone())).is_err());
    the_network_answers_a_navigation_of(&world, world.page, elsewhere.clone());
    assert_eq!(says(&world, M::SetFinalUrl(elsewhere)), Ok(()));
}

#[test]
fn check_16_an_answer_to_a_navigation_of_another_page_is_not_this_pages() {
    let world = world();
    let second = pipeline(1, 2);
    world.record.hold_pipeline(second, world.webview, &own());
    let elsewhere = url("http://www.own.example/another.html");
    the_network_answers_a_navigation_of(&world, second, elsewhere.clone());
    assert_eq!(
        says_for(
            &world,
            world.webview,
            second,
            M::SetFinalUrl(elsewhere.clone())
        ),
        Ok(())
    );
    assert!(says(&world, M::SetFinalUrl(elsewhere)).is_err());
}

#[test]
fn check_16_only_a_navigation_that_the_constellation_named_for_the_page_is_answered_for_it() {
    // `resource::navigation_to_a_named_address` in front of `resource::note_answer`: the page
    // number in a navigation is the process's word, so the answer is noted for it only if the
    // constellation named an address for that very page, and the process has not used the name
    // already (the second review of #396, and of #395).
    let world = world();
    let bank = url("https://shop.other.example/login");
    let elsewhere = url("http://www.own.example/another.html");

    // The constellation names the address of the world's page. A page that the process holds but
    // that nobody named an address for, and one that the process made up a number for, cannot use
    // that name: their navigations are refused, so nothing is answered for them, and the process
    // cannot have the page said to be at another address.
    world.record.name_page(world.page, &own());
    let unnamed = pipeline(1, 2);
    world.record.hold_pipeline(unnamed, world.webview, &own());
    let made_up = pipeline(OWN_NAMESPACE, 7);
    for page in [unnamed, made_up] {
        let (message, received) = a_navigation_of(&world, page, own());
        assert!(preck_broker::resource::rule(&world.record, message).is_none());
        assert!(matches!(
            received.try_recv(),
            Ok(net_traits::FetchResponseMsg::ProcessResponse(_, Err(_)))
        ));
    }
    assert!(says_for(&world, world.webview, unnamed, M::SetFinalUrl(bank.clone())).is_err());

    // The page that was named: its navigation is passed on once, and the network answers it.
    let (message, _received) = a_navigation_of(&world, world.page, own());
    let passed = preck_broker::resource::rule(&world.record, message).expect("the named page");
    the_network_answers(&world, passed, world.page, &elsewhere, None);
    assert_eq!(says(&world, M::SetFinalUrl(elsewhere)), Ok(()));

    // The same page's navigation again (the name is used up): refused. The process cannot make
    // the network answer it again, so a bank's address is not one that it can have noted.
    let (message, received) = a_navigation_of(&world, world.page, own());
    assert!(preck_broker::resource::rule(&world.record, message).is_none());
    assert!(matches!(
        received.try_recv(),
        Ok(net_traits::FetchResponseMsg::ProcessResponse(_, Err(_)))
    ));
    assert!(says(&world, M::SetFinalUrl(bank.clone())).is_err());
    // Nor is another site's address one that the page may navigate to.
    let (message, _received) = a_navigation_of(&world, world.page, bank.clone());
    assert!(preck_broker::resource::rule(&world.record, message).is_none());
    assert!(says(&world, M::SetFinalUrl(bank)).is_err());
}

#[test]
fn check_16_an_address_that_the_network_gave_one_page_is_not_another_pages() {
    // A page that a redirect leads to another address of its site is at that address, for that
    // page and no other. (A redirect to another site is another process's page, #941.)
    let world = world();
    let bank = url("https://login.own.example/login");
    let attacker = url("http://www.own.example/redirect.html");
    let second = pipeline(1, 2);
    world.record.hold_pipeline(second, world.webview, &own());

    world.record.name_page(world.page, &attacker);
    let (message, _received) = a_navigation_of(&world, world.page, attacker.clone());
    let passed = preck_broker::resource::rule(&world.record, message).expect("the named page");
    the_network_answers(&world, passed, world.page, &attacker, Some(&bank));
    // The network said that this page redirects to the bank: the process may follow it, and say
    // that the page is there.
    assert!(world.record.is_answered_with(world.page, &attacker, &bank));
    assert_eq!(says(&world, M::SetFinalUrl(bank.clone())), Ok(()));
    // ... and no other page of the process may say that it is at the bank: not the page that
    // the process holds, and not the one that it made a number for.
    assert!(says_for(&world, world.webview, second, M::SetFinalUrl(bank.clone())).is_err());
    let made_up = pipeline(OWN_NAMESPACE, 7);
    assert!(says_for(&world, world.webview, made_up, M::SetFinalUrl(bank)).is_err());
}

#[test]
fn check_16_an_answer_that_leads_to_a_file_or_another_scheme_is_not_a_final_address() {
    // `ProcessRecord::hold_answer_for_pipeline` notes only `http` and `https` addresses.
    let world = world();
    let attacker = url("http://www.own.example/redirect.html");
    world.record.name_page(world.page, &attacker);
    let (message, _received) = a_navigation_of(&world, world.page, attacker.clone());
    let passed = preck_broker::resource::rule(&world.record, message).expect("the named page");
    let file = url("file:///etc/hostname");
    the_network_answers(&world, passed, world.page, &attacker, Some(&file));
    assert_eq!(says(&world, M::SetFinalUrl(attacker)), Ok(()));
    assert!(says(&world, M::SetFinalUrl(file)).is_err());
}

/// What the constellation says of its pages, for [`constellation::check_named`].
struct Known {
    pipelines_in_process_or_above: HashSet<PipelineId>,
    contexts_in_group: HashSet<BrowsingContextId>,
    iframes_of_the_process: HashSet<BrowsingContextId>,
    top_level: bool,
}

impl Pages for Known {
    fn pipeline_in_process_or_above(&self, _: PipelineId, pipeline: PipelineId) -> Option<bool> {
        Some(self.pipelines_in_process_or_above.contains(&pipeline))
    }
    fn browsing_context_in_group(&self, _: PipelineId, context: BrowsingContextId) -> Option<bool> {
        Some(self.contexts_in_group.contains(&context))
    }
    fn iframe_in_process_of(&self, _: PipelineId, context: BrowsingContextId) -> Option<bool> {
        Some(self.iframes_of_the_process.contains(&context))
    }
    fn is_top_level_page(&self, _: PipelineId) -> Option<bool> {
        Some(self.top_level)
    }
    fn knows_page(&self, _: PipelineId) -> bool {
        true
    }
    fn is_being_closed(&self, _: PipelineId) -> bool {
        false
    }
    fn was_asked_to_evaluate(&self, _: PipelineId, _: JavaScriptEvaluationId) -> Option<bool> {
        None
    }
    fn was_asked_for_pdf(&self, _: PipelineId, _: PdfRequestId) -> Option<bool> {
        None
    }
}

/// What the constellation knows of nothing: every page has closed.
struct Closed;

impl Pages for Closed {
    fn pipeline_in_process_or_above(&self, _: PipelineId, _: PipelineId) -> Option<bool> {
        None
    }
    fn browsing_context_in_group(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        None
    }
    fn iframe_in_process_of(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        None
    }
    fn is_top_level_page(&self, _: PipelineId) -> Option<bool> {
        None
    }
    fn knows_page(&self, _: PipelineId) -> bool {
        true
    }
    fn is_being_closed(&self, _: PipelineId) -> bool {
        false
    }
    fn was_asked_to_evaluate(&self, _: PipelineId, _: JavaScriptEvaluationId) -> Option<bool> {
        None
    }
    fn was_asked_for_pdf(&self, _: PipelineId, _: PdfRequestId) -> Option<bool> {
        None
    }
}

/// What the constellation knows of a page that is not one of its own: the sender is no page that it
/// has, and it knows of none.
struct Stranger;

impl Pages for Stranger {
    fn pipeline_in_process_or_above(&self, _: PipelineId, _: PipelineId) -> Option<bool> {
        None
    }
    fn browsing_context_in_group(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        None
    }
    fn iframe_in_process_of(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        None
    }
    fn is_top_level_page(&self, _: PipelineId) -> Option<bool> {
        None
    }
    fn knows_page(&self, _: PipelineId) -> bool {
        false
    }
    fn is_being_closed(&self, _: PipelineId) -> bool {
        false
    }
    fn was_asked_to_evaluate(&self, _: PipelineId, _: JavaScriptEvaluationId) -> Option<bool> {
        None
    }
    fn was_asked_for_pdf(&self, _: PipelineId, _: PdfRequestId) -> Option<bool> {
        None
    }
}

#[test]
fn check_41_a_visible_part_is_a_rectangle_of_a_frame_of_the_process() {
    // The `IFrameVisibleParts` arm of `constellation::check`, and `constellation::named`.
    let world = world();
    let frame = context(1, 10);
    let message = |visible_part| {
        (
            world.webview,
            world.page,
            M::IFrameVisibleParts(vec![IFrameVisiblePart {
                browsing_context_id: frame,
                visible_part,
                frame_hidden: false,
            }]),
        )
    };
    let rect =
        |x, y, width, height| Some(Rect::new(Point2D::new(x, y), Size2D::new(width, height)));

    assert!(constellation::check(&world.record, &message(None)).is_ok());
    // Edge to edge is in view, as `IntersectionObserver` counts it.
    assert!(constellation::check(&world.record, &message(rect(0., 0., 0., 0.))).is_ok());
    assert!(constellation::check(&world.record, &message(rect(0., 300., 300., 100.))).is_ok());
    for bad in [
        rect(f32::NAN, 0., 1., 1.),
        rect(0., f32::INFINITY, 1., 1.),
        rect(0., 0., f32::NAN, 1.),
        rect(0., 0., 1., f32::INFINITY),
        rect(0., 0., -1., 1.),
        rect(0., 0., 1., -1.),
    ] {
        assert!(
            constellation::check(&world.record, &message(bad)).is_err(),
            "{bad:?}"
        );
    }

    let known = |frames: &[BrowsingContextId]| Known {
        pipelines_in_process_or_above: HashSet::new(),
        contexts_in_group: HashSet::new(),
        iframes_of_the_process: frames.iter().copied().collect(),
        top_level: true,
    };
    assert!(constellation::check_named(&known(&[frame]), &message(None)).is_ok());
    assert!(constellation::check_named(&known(&[]), &message(None)).is_err());
}

#[test]
fn check_17_a_page_that_a_message_names_of_another_process_is_one_of_the_browsing_context_group() {
    // `constellation::named` and `constellation::check_named`.
    let world = world();
    let (count_sender, _count_receiver) = channel::<usize>().expect("a channel");
    let (top_sender, _top_receiver) = channel::<Option<WebViewId>>().expect("a channel");

    let in_group_context = context(1, 10);
    let outside_context = context(1, 20);
    let known = Known {
        pipelines_in_process_or_above: HashSet::from([world.page]),
        contexts_in_group: HashSet::from([in_group_context]),
        iframes_of_the_process: HashSet::from([in_group_context]),
        top_level: false,
    };
    let message = |content| (world.webview, world.page, content);

    // A page named by a browsing context.
    for (name, inside, outside) in [
        (
            "GetTopForBrowsingContext",
            M::GetTopForBrowsingContext(in_group_context, top_sender.clone()),
            M::GetTopForBrowsingContext(outside_context, top_sender.clone()),
        ),
        (
            "GetChildBrowsingContextCount",
            M::GetChildBrowsingContextCount(in_group_context, count_sender.clone()),
            M::GetChildBrowsingContextCount(outside_context, count_sender),
        ),
        (
            "PostMessage",
            M::PostMessage {
                target: in_group_context,
                source: world.page,
                target_origin: None,
                source_origin: origin(&own()),
                data: Default::default(),
            },
            M::PostMessage {
                target: outside_context,
                source: world.page,
                target_origin: None,
                source_origin: origin(&own()),
                data: Default::default(),
            },
        ),
    ] {
        assert!(
            constellation::check_named(&known, &message(inside)).is_ok(),
            "{name}"
        );
        assert!(
            constellation::check_named(&known, &message(outside)).is_err(),
            "{name}"
        );
    }

    // An iframe is one that a page of the sender's process embeds.
    let (removed_sender, _removed_receiver) = channel::<()>().expect("a channel");
    assert!(
        constellation::check_named(
            &known,
            &message(M::RemoveIFrame(in_group_context, removed_sender.clone()))
        )
        .is_ok()
    );
    assert!(
        constellation::check_named(
            &known,
            &message(M::RemoveIFrame(outside_context, removed_sender))
        )
        .is_err(),
        "an iframe that another process's page embeds"
    );

    // So is an iframe that is loaded into. Which page it shows is not the process's to say, and
    // the message has no word about it (`components/constellation/frame_load.rs`).
    let load_into = |frame: BrowsingContextId| {
        message(M::ScriptLoadedURLInIFrame(iframe_load(
            world.page,
            world.webview,
            PipelineId::new(),
            frame,
            other(),
        )))
    };
    assert!(constellation::check_named(&known, &load_into(in_group_context)).is_ok());
    assert!(constellation::check_named(&known, &load_into(outside_context)).is_err());

    // What an iframe's element has is said by the page that embeds it.
    assert!(
        constellation::check_named(
            &known,
            &message(M::SetFrameTargetSnapshotParams(
                in_group_context,
                Default::default()
            ))
        )
        .is_ok()
    );
    assert!(
        constellation::check_named(
            &known,
            &message(M::SetFrameTargetSnapshotParams(
                outside_context,
                Default::default()
            ))
        )
        .is_err(),
        "an iframe that another process's page embeds"
    );

    // Only the top-level page closes its web view.
    assert!(
        constellation::check_named(&known, &message(M::DiscardTopLevelBrowsingContext)).is_err()
    );
    let top = Known {
        top_level: true,
        ..known
    };
    assert!(constellation::check_named(&top, &message(M::DiscardTopLevelBrowsingContext)).is_ok());

    // A page that has closed is not another's: the message has no effect, as before.
    assert!(
        constellation::check_named(
            &Closed,
            &message(M::GetTopForBrowsingContext(outside_context, top_sender))
        )
        .is_ok()
    );

    // And what the table lists as naming nothing names nothing.
    assert!(constellation::named(&M::PipelineExited).is_empty());
}

#[test]
fn check_17_the_origin_of_a_page_is_told_to_its_process_and_to_those_of_the_frames_in_it() {
    // `constellation::named` (`Named::OwnOrAncestor`) and `constellation::check_named`. Which
    // pages are above which is `components/constellation/ancestors.rs`, with tests of its own.
    let world = world();
    let parent = pipeline(1, 10);
    let sibling = pipeline(1, 11);
    let known = Known {
        pipelines_in_process_or_above: HashSet::from([world.page, parent]),
        contexts_in_group: HashSet::new(),
        iframes_of_the_process: HashSet::new(),
        top_level: false,
    };
    let asks = |named: PipelineId| -> Vec<M> {
        vec![
            M::GetDocumentOrigin(named, channel().expect("a channel").0),
            M::GetDocumentOriginDetails(named, channel().expect("a channel").0),
        ]
    };
    let checked = |passes: &dyn Fn(&(WebViewId, PipelineId, M)) -> bool, named: PipelineId| {
        asks(named)
            .into_iter()
            .map(|content| passes(&(world.webview, world.page, content)))
            .collect::<Vec<bool>>()
    };
    let of_known = |message: &_| constellation::check_named(&known, message).is_ok();
    assert_eq!(checked(&of_known, world.page), [true, true], "its own");
    assert_eq!(checked(&of_known, parent), [true, true], "its parent's");
    assert_eq!(checked(&of_known, sibling), [false, false], "a sibling's");
    // A page that has closed: the question has no effect, as before.
    let of_closed = |message: &_| constellation::check_named(&Closed, message).is_ok();
    assert_eq!(checked(&of_closed, sibling), [true, true], "a closed page");

    for content in asks(sibling) {
        assert_eq!(
            constellation::named(&content),
            vec![Named::OwnOrAncestor(sibling)]
        );
    }
    // A refused question is answered as one for a page that nobody knows.
    let (reply, answer) = channel().expect("a channel");
    constellation::answer_refusal(M::GetDocumentOrigin(sibling, reply));
    assert!(matches!(answer.recv(), Ok(None)));
    let (reply, answer) = channel().expect("a channel");
    constellation::answer_refusal(M::GetDocumentOriginDetails(sibling, reply));
    assert!(matches!(answer.recv(), Ok(None)));
}

/// The messages that name a page by its pipeline and do not ask for its origin.
const ABOUT_A_PAGE: [&str; 3] = [
    "GetBrowsingContextInfo",
    "IsCurrentlyFullyActive",
    "ForwardKeyboardScroll",
];

/// The message `name` of [`ABOUT_A_PAGE`] about the page `named`, put to
/// [`constellation::rule_named`] for the page of the process: whether it was passed on. If it was
/// not, what waits for an answer has got the one for a page that nobody knows.
fn passes_about(world: &World, pages: &impl Pages, name: &str, named: PipelineId) -> bool {
    let rule = |content: M| {
        let message = (world.webview, world.page, content);
        constellation::rule_named(&world.record, pages, message).is_some()
    };
    match name {
        "GetBrowsingContextInfo" => {
            let (reply, answer) = channel().expect("a channel");
            let passed = rule(M::GetBrowsingContextInfo(named, reply));
            assert!(passed || matches!(answer.recv(), Ok(None)), "{name}");
            passed
        },
        "IsCurrentlyFullyActive" => {
            let (reply, answer) = channel().expect("a channel");
            let passed = rule(M::IsCurrentlyFullyActive(named, reply));
            assert!(passed || matches!(answer.recv(), Ok(false)), "{name}");
            passed
        },
        "ForwardKeyboardScroll" => {
            rule(M::ForwardKeyboardScroll(named, KeyboardScroll::Down, false))
        },
        _ => panic!("{name} is not in the list"),
    }
}

#[test]
fn check_17_a_page_is_named_by_its_process_and_by_those_of_the_frames_in_it() {
    // `constellation::named` (`Named::OwnOrAncestor`) and `constellation::check_named`, for the
    // messages that do not ask for an origin.
    let world = world();
    let parent = pipeline(1, 10);
    // A frame beside the page, or another window's page: in its browsing context group.
    let sibling = pipeline(1, 11);
    let known = Known {
        pipelines_in_process_or_above: HashSet::from([world.page, parent]),
        contexts_in_group: HashSet::new(),
        iframes_of_the_process: HashSet::new(),
        top_level: false,
    };
    for name in ABOUT_A_PAGE {
        let passes = |named| passes_about(&world, &known, name, named);
        let before = world.record.refused();
        assert!(passes(world.page), "{name}: its own");
        assert!(passes(parent), "{name}: its parent");
        assert_eq!(world.record.refused(), before, "{name}");
        assert!(!passes(sibling), "{name}: a sibling");
        assert_eq!(world.record.refused(), before + 1, "{name}");
        // A page that has closed: the message has no effect, as before.
        let passed = passes_about(&world, &Closed, name, sibling);
        assert!(passed, "{name}: a closed page");
    }
}

#[test]
fn check_17_a_page_that_is_being_closed_may_name_the_page_that_was_above_it() {
    // `constellation::rule_named`: for every message that names a page by its pipeline, not only
    // for one that asks for an origin.
    let world = world();
    let parent = pipeline(1, 10);
    for name in ABOUT_A_PAGE {
        let passes = |pages: &Closing| passes_about(&world, pages, name, parent);
        let before = world.record.refused();
        let mut pages = Closing {
            known: HashSet::from([world.page]),
            being_closed: HashSet::from([world.page]),
            own_or_above: false,
        };
        assert!(!passes(&pages), "{name} of a page that is being closed");
        assert_eq!(world.record.refused(), before, "{name} is no refusal");
        pages.being_closed.clear();
        assert!(!passes(&pages), "{name} of a page that is there");
        assert_eq!(world.record.refused(), before + 1, "{name} is a refusal");
    }
}

/// What the constellation says while it closes pages, for [`constellation::rule_named`].
struct Closing {
    known: HashSet<PipelineId>,
    being_closed: HashSet<PipelineId>,
    /// Whether the page that is asked about is the process's, or above one of its pages.
    own_or_above: bool,
}

impl Pages for Closing {
    fn pipeline_in_process_or_above(&self, _: PipelineId, _: PipelineId) -> Option<bool> {
        Some(self.own_or_above)
    }
    fn browsing_context_in_group(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        Some(false)
    }
    fn iframe_in_process_of(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        Some(false)
    }
    fn is_top_level_page(&self, _: PipelineId) -> Option<bool> {
        Some(false)
    }
    fn knows_page(&self, pipeline: PipelineId) -> bool {
        self.known.contains(&pipeline)
    }
    fn is_being_closed(&self, pipeline: PipelineId) -> bool {
        self.being_closed.contains(&pipeline)
    }
    fn was_asked_to_evaluate(&self, _: PipelineId, _: JavaScriptEvaluationId) -> Option<bool> {
        None
    }
    fn was_asked_for_pdf(&self, _: PipelineId, _: PdfRequestId) -> Option<bool> {
        None
    }
}

/// What became of a question.
#[derive(Debug, Eq, PartialEq)]
enum Became {
    PassedOn,
    /// Answered `None`, and not counted as a refusal.
    AnsweredNone,
    /// Answered `None`, and counted.
    Refused,
}

#[test]
fn check_17_a_page_that_is_being_closed_is_told_no_origin_and_that_is_no_refusal() {
    // `constellation::rule_named`, `Pages::is_being_closed`. A frame that was loading when it was
    // removed asks for the origin of its parent, and the constellation has forgotten what is above
    // it. That the constellation says so of the right pages has no unit test.
    let world = world();
    let parent = pipeline(1, 10);
    let made = PipelineId::new();
    let elsewhere = pipeline(1, 11);
    let became = |record: &ProcessRecord, pages: &Closing, webview: WebViewId, sender| {
        let mut both = Vec::new();
        for details in [false, true] {
            let before = record.refused();
            let (passed, none) = if details {
                let (reply, answer) = channel().expect("a channel");
                let question = M::GetDocumentOriginDetails(parent, reply);
                let passed = constellation::rule_named(record, pages, (webview, sender, question));
                let none = passed.is_none() && matches!(answer.recv(), Ok(None));
                (passed, none)
            } else {
                let (reply, answer) = channel().expect("a channel");
                let question = M::GetDocumentOrigin(parent, reply);
                let passed = constellation::rule_named(record, pages, (webview, sender, question));
                let none = passed.is_none() && matches!(answer.recv(), Ok(None));
                (passed, none)
            };
            both.push(match (passed, record.refused() - before) {
                (Some((_, said, _)), 0) => {
                    assert_eq!(said, sender, "it is still sent for the page that asked");
                    Became::PassedOn
                },
                (None, 0) if none => Became::AnsweredNone,
                (None, 1) if none => Became::Refused,
                (passed, count) => panic!("passed on: {}, {count}", passed.is_some()),
            });
        }
        assert_eq!(both[0], both[1], "the two messages have one rule");
        both.remove(0)
    };
    let pages = |being_closed: &[PipelineId], own_or_above: bool| Closing {
        known: HashSet::from([world.page, elsewhere]),
        being_closed: being_closed.iter().copied().collect(),
        own_or_above,
    };
    let of = |pages: &Closing, sender| became(&world.record, pages, world.webview, sender);

    // The page that asks is being closed: `None`, whatever is still above it.
    assert_eq!(
        of(&pages(&[world.page], false), world.page),
        Became::AnsweredNone
    );
    assert_eq!(
        of(&pages(&[world.page], true), world.page),
        Became::AnsweredNone
    );
    // It is not, also when another page is: as ever.
    assert_eq!(of(&pages(&[elsewhere], false), world.page), Became::Refused);
    assert_eq!(of(&pages(&[elsewhere], true), world.page), Became::PassedOn);

    // An iframe that the constellation has not heard of is judged as the page of its web view.
    assert_eq!(of(&pages(&[world.page], false), made), Became::AnsweredNone);
    assert_eq!(of(&pages(&[world.page], true), made), Became::PassedOn);
    assert_eq!(of(&pages(&[], false), made), Became::Refused);
    // For a web view that is none of the process's, as a page of any that it holds: one that stays
    // is enough to refuse.
    let another_window = WebViewId::new(PainterId::from(IdNamespace(5)));
    world
        .record
        .hold_pipeline(elsewhere, another_window, &own());
    let of_no_window = |pages: &Closing| became(&world.record, pages, world.foreign_webview, made);
    assert_eq!(of_no_window(&pages(&[world.page], false)), Became::Refused);
    assert_eq!(
        of_no_window(&pages(&[world.page, elsewhere], false)),
        Became::AnsweredNone
    );

    // A question about something else than a page above is refused and counted, as before.
    let before = world.record.refused();
    let (reply, answer) = channel().expect("a channel");
    let question = M::GetTopForBrowsingContext(context(1, 10), reply);
    let message = (world.webview, world.page, question);
    let closing = pages(&[world.page], false);
    assert!(constellation::rule_named(&world.record, &closing, message).is_none());
    assert!(matches!(answer.recv(), Ok(None)));
    assert_eq!(world.record.refused(), before + 1);

    // A process that holds no page is refused.
    world.record.release_pipeline(world.page);
    world.record.release_pipeline(elsewhere);
    assert_eq!(of(&pages(&[world.page], false), made), Became::Refused);
}

#[test]
fn a_refused_query_is_answered_and_not_waited_for() {
    // `constellation::rule`, `answer_refusal`.
    let world = world();
    let (sender, receiver) =
        channel::<Option<(BrowsingContextId, Option<PipelineId>)>>().expect("a channel");
    let passed = constellation::rule(
        &world.record,
        (
            world.foreign_webview,
            world.foreign_page,
            M::GetBrowsingContextInfo(world.page, sender),
        ),
    );
    assert!(passed.is_none());
    assert_eq!(receiver.recv().expect("an answer"), None);
    assert_eq!(world.record.refused(), 1);

    // A page whose iframe is not removed waits for the word that it is.
    let (sender, receiver) = channel::<()>().expect("a channel");
    let removal = M::RemoveIFrame(context(1, 10), sender);
    let passed = constellation::rule(
        &world.record,
        (world.foreign_webview, world.foreign_page, removal),
    );
    assert!(passed.is_none());
    receiver.recv().expect("an answer");
    assert_eq!(world.record.refused(), 2);
}

#[test]
fn check_13_a_page_asks_about_its_parent_in_another_process_for_itself() {
    // `constellation::rule`: the page of an iframe of another site asks about its parent, in
    // another process, and says that it is the one that asks. It does not speak for the parent.
    let world = world();
    let parent = world.foreign_page;
    let asked = |webview: WebViewId, sender: PipelineId, named: PipelineId| {
        let (reply, _) = channel().expect("a channel");
        constellation::rule(
            &world.record,
            (webview, sender, M::GetBrowsingContextInfo(named, reply)),
        )
    };
    let (_, sender, _) = asked(world.webview, world.page, parent).expect("passed on");
    assert_eq!(sender, world.page);
    assert!(asked(world.webview, parent, parent).is_none());
    assert!(asked(world.foreign_webview, world.page, parent).is_none());
}

fn painting(world: &World, message: PaintMessage) -> Result<(), String> {
    paint::check(&world.record, &message)
        .map_err(|refused| format!("{}: {}", refused.message, refused.reason))
}

#[test]
fn check_18_a_font_instance_names_few_variations() {
    // `paint::check`: the instance of a web font does not pass the font service, so its
    // variations are counted here.
    let world = world();
    let painter = PainterId::from(world.webview);
    world.record.hold_font_key(font_of(painter, 1));
    world.record.hold_font_instance_key(instance_of(painter, 1));
    assert!(paint::rule(&world.record, add_font(painter, font_of(painter, 1))).is_some());
    let instance = |count: usize| {
        PaintMessage::AddFontInstance(
            painter,
            instance_of(painter, 1),
            font_of(painter, 1),
            16.0,
            FontInstanceOptions::default(),
            FontInstancePlatformOptions::default(),
            vec![FontVariation { tag: 0, value: 1.0 }; count],
        )
    };
    assert_eq!(painting(&world, instance(MOST_FONT_VARIATIONS)), Ok(()));
    assert!(painting(&world, instance(MOST_FONT_VARIATIONS + 1)).is_err());
}

fn font_of(painter: PainterId, number: u32) -> FontKey {
    FontKey(painter.into(), number)
}

fn instance_of(painter: PainterId, number: u32) -> FontInstanceKey {
    FontInstanceKey(painter.into(), number)
}

fn add_font(painter: PainterId, font: FontKey) -> PaintMessage {
    PaintMessage::AddFont(
        painter,
        font,
        Arc::new(GenericSharedMemory::from_bytes(b"a font")),
        0,
    )
}

fn add_instance(painter: PainterId, instance: FontInstanceKey, font: FontKey) -> PaintMessage {
    PaintMessage::AddFontInstance(
        painter,
        instance,
        font,
        16.0,
        FontInstanceOptions::default(),
        FontInstancePlatformOptions::default(),
        Vec::new(),
    )
}

#[test]
fn check_18_a_font_instance_is_of_a_font_that_the_process_added_and_not_deleted() {
    // `paint::check` and `paint::rule` (#968): WebRender `assert!`s that it knows the font.
    let world = world();
    let record = &world.record;
    let painter = PainterId::from(world.webview);
    let font = font_of(painter, 1);
    let instance = instance_of(painter, 2);
    let passes = |message| paint::rule(record, message).is_some();
    record.hold_font_key(font);
    record.hold_font_instance_key(instance);

    assert!(!passes(add_instance(painter, instance, font)));
    assert!(passes(add_font(painter, font)));
    assert!(passes(add_instance(painter, instance, font)));

    // Another process of the same window has not added it.
    let another = ProcessRecord::quiet("test");
    another.set_own_namespace(PipelineNamespaceId(OWN_NAMESPACE));
    another.hold_url(&own());
    another.hold_pipeline(world.page, world.webview, &own());
    another.hold_font_instance_key(instance);
    assert!(paint::rule(&another, add_instance(painter, instance, font)).is_none());
    assert_eq!(another.refused(), 1);
    // And cannot delete it, or its instance: painting does not hear of them.
    let Some(PaintMessage::RemoveFonts(_, fonts, instances)) = paint::rule(
        &another,
        PaintMessage::RemoveFonts(painter, vec![font], vec![instance]),
    ) else {
        panic!("what is left of the message passes");
    };
    assert!(fonts.is_empty() && instances.is_empty());
    assert_eq!(another.refused(), 2);
    assert!(passes(add_instance(painter, instance, font)));

    // What a process added, it deletes, and only that of what it names.
    let refused = record.refused();
    let Some(PaintMessage::RemoveFonts(_, fonts, instances)) = paint::rule(
        record,
        PaintMessage::RemoveFonts(
            painter,
            vec![font, font_of(painter, 3)],
            vec![instance, instance_of(painter, 4)],
        ),
    ) else {
        panic!("the message passes");
    };
    assert_eq!((fonts, instances), (vec![font], vec![instance]));
    assert_eq!(record.refused(), refused + 1);
    // Deleted.
    assert!(!passes(add_instance(painter, instance, font)));
    let Some(PaintMessage::RemoveFonts(_, fonts, instances)) = paint::rule(
        record,
        PaintMessage::RemoveFonts(painter, vec![font], vec![instance]),
    ) else {
        panic!("the message passes");
    };
    assert!(fonts.is_empty() && instances.is_empty());
}

#[test]
fn check_18_the_keys_of_a_font_are_of_the_window_that_the_message_is_for() {
    let world = world();
    let record = &world.record;
    let painter = PainterId::from(world.webview);
    let elsewhere = PainterId::from(world.foreign_webview);
    let passes = |message| paint::rule(record, message).is_some();
    // Given, so that only the window of a key is what refuses.
    record.hold_font_key(font_of(elsewhere, 1));
    record.hold_font_key(font_of(painter, 1));
    record.hold_font_instance_key(instance_of(elsewhere, 2));
    assert!(!passes(add_font(painter, font_of(elsewhere, 1))));
    assert!(passes(add_font(painter, font_of(painter, 1))));
    assert!(!passes(add_instance(
        painter,
        instance_of(elsewhere, 2),
        font_of(painter, 1)
    )));
    // A font of this window in a message for another is not that window's.
    record.hold_pipeline(PipelineId::new(), world.foreign_webview, &own());
    assert!(!passes(add_instance(
        elsewhere,
        instance_of(elsewhere, 2),
        font_of(painter, 1)
    )));
}

#[test]
fn check_18_a_font_or_instance_under_the_key_of_no_font_is_refused() {
    // `paint::check` (#1031): what a process that is out of keys is answered with.
    let world = world();
    let record = &world.record;
    let painter = PainterId::from(world.webview);
    let passes = |message| paint::rule(record, message).is_some();
    // Given (#1028), as the service does for a window that is gone, so that only the number is
    // what refuses.
    record.hold_font_key(unused_font_key(painter));
    record.hold_font_key(font_of(painter, 1));
    record.hold_font_instance_key(unused_font_instance_key(painter));
    record.hold_font_instance_key(instance_of(painter, 2));
    assert!(!passes(add_font(painter, unused_font_key(painter))));
    let font = font_of(painter, 1);
    assert!(passes(add_font(painter, font)));
    assert!(!passes(add_instance(
        painter,
        unused_font_instance_key(painter),
        font
    )));
    assert!(passes(add_instance(painter, instance_of(painter, 2), font)));
    assert_eq!(record.refused(), 2);
}

/// Check 50: the engine names the keys of instances that were refused for a limit, when it
/// removes their font.
#[test]
fn check_50_removing_what_was_not_added_does_not_end_a_process() {
    let world = world();
    let record = &world.record;
    let painter = PainterId::from(world.webview);
    never_ends::never_ends(record, || {
        let message = PaintMessage::RemoveFonts(painter, Vec::new(), vec![instance_of(painter, 1)]);
        assert!(paint::rule(record, message).is_some());
    });
}

/// Check 50: a page that has all the keys that it may have is answered with the key of none,
/// and the engine adds under it all the same.
#[test]
fn check_50_adding_under_the_key_of_no_font_does_not_end_a_process() {
    let world = world();
    let record = &world.record;
    let painter = PainterId::from(world.webview);
    let none = unused_font_key(painter);
    let font = font_of(painter, 1);
    record.hold_font_key(font);
    record.hold_font_instance_key(instance_of(painter, 2));
    let refused = |message| assert!(paint::rule(record, message).is_none());

    never_ends::never_ends(record, || refused(add_font(painter, none)));
    never_ends::never_ends(record, || {
        refused(add_instance(painter, instance_of(painter, 2), none))
    });
    assert!(paint::rule(record, add_font(painter, font)).is_some());
    let unused = unused_font_instance_key(painter);
    never_ends::never_ends(record, || refused(add_instance(painter, unused, font)));
}

#[test]
fn check_18_a_font_and_an_instance_are_added_only_under_a_key_that_the_process_was_given() {
    // `paint::check` (#1028).
    let world = world();
    let record = &world.record;
    let painter = PainterId::from(world.webview);
    let passes = |message| paint::rule(record, message).is_some();
    let (font, instance) = (font_of(painter, 1), instance_of(painter, 2));

    assert!(!passes(add_font(painter, font)));
    record.hold_font_key(font);
    assert!(passes(add_font(painter, font)));
    // Adding it again is not another key.
    assert!(passes(add_font(painter, font)));
    assert!(!passes(add_instance(painter, instance, font)));
    record.hold_font_instance_key(instance);
    assert!(passes(add_instance(painter, instance, font)));
    assert_eq!(record.refused(), 2);

    // A key that the process has deleted is not its own any more.
    let delete = |fonts, instances| PaintMessage::RemoveFonts(painter, fonts, instances);
    assert!(passes(delete(Vec::new(), vec![instance])));
    assert!(!passes(add_instance(painter, instance, font)));
    assert!(passes(delete(vec![font], Vec::new())));
    assert!(!passes(add_font(painter, font)));
    assert_eq!(record.refused(), 4);
}

#[test]
fn check_18_font_keys_are_asked_of_painting_by_the_first_process_only() {
    // The font service of the first process asks, and a content process gets its keys from it.
    // The window is the process's own, so that only the sender is what refuses.
    let world = world();
    let record = &world.record;
    let (reply, _answer) = channel().expect("a channel");
    let message = PaintMessage::GenerateFontKeys(1, 1, reply, PainterId::from(world.webview));
    assert!(paint::rule(record, message).is_none(), "not passed on");
    assert_eq!(record.refused(), 1, "{:?}", record.refusals());
    let refused = &record.refusals()[0];
    assert_eq!(refused.message, "GenerateFontKeys");
    assert!(
        refused.reason.contains("only the first process"),
        "{refused:?}"
    );
}

#[test]
fn check_18_a_system_font_is_added_by_the_first_process_only() {
    // The handle names a file, which painting opens.
    let world = world();
    let painter = PainterId::from(world.webview);
    let message = PaintMessage::AddSystemFont(
        painter,
        font_of(painter, 1),
        NativeFontHandle {
            path: "a-file-of-the-first-process".into(),
            index: 0,
        },
    );
    assert!(painting(&world, message).is_err());
}

/// An `UpdateImages` of the process's own window.
fn update_images(world: &World, updates: Vec<ImageUpdate>) -> Result<(), String> {
    painting(
        world,
        PaintMessage::UpdateImages(PainterId::from(world.webview), updates.into()),
    )
}

/// 4 by 3 pixels of 4 bytes: 48 bytes.
fn small_image() -> ImageDescriptor {
    ImageDescriptor::new(4, 3, ImageFormat::BGRA8, ImageDescriptorFlags::empty())
}

/// The key of an image that [`world_with_images`] has added.
const ADDED: ImageKey = ImageKey(IdNamespace(3), 9);

/// A process that has the keys 1 and 2 of its window, and an image in painting, [`ADDED`].
fn world_with_images() -> World {
    let world = world();
    let new = [1, 2].map(|key| ImageKey::new(IdNamespace(3), key));
    world.record.hold_image_keys(new);
    world.record.hold_image_keys([ADDED]);
    let data = SerializableImageData::Raw(GenericSharedMemory::from_byte(0, 48));
    let add = ImageUpdate::AddImage(ADDED, small_image(), data, false);
    let painter = PainterId::from(world.webview);
    let message = PaintMessage::UpdateImages(painter, vec![add].into());
    assert!(paint::rule(&world.record, message).is_some());
    world
}

/// Each update that carries the data of an image, with `data` made for each, as a process of
/// [`world_with_images`] may name it.
fn updates_with(data: impl Fn() -> SerializableImageData) -> [(&'static str, ImageUpdate); 2] {
    let new = ImageKey::new(IdNamespace(3), 1);
    [
        (
            "AddImage",
            ImageUpdate::AddImage(new, small_image(), data(), false),
        ),
        (
            "UpdateImage",
            ImageUpdate::UpdateImage(ADDED, small_image(), data(), None),
        ),
    ]
}

#[test]
fn check_18_an_external_image_is_the_first_processs_own() {
    // `paint::image`.
    let world = world_with_images();
    for image_type in [
        ExternalImageType::TextureHandle(ImageBufferKind::Texture2D),
        ExternalImageType::Buffer,
    ] {
        let external = || {
            SerializableImageData::External(ExternalImageData {
                id: ExternalImageId(1),
                channel_index: 0,
                image_type,
                normalized_uvs: false,
            })
        };
        for (name, update) in updates_with(external) {
            // After an update that may be sent: each one is looked at.
            let delete = ImageUpdate::DeleteImage(ADDED);
            let refused = update_images(&world, vec![delete, update]).expect_err(name);
            assert!(refused.contains("external image"), "{name}: {refused}");
        }
    }
}

#[test]
fn check_18_an_image_lies_within_its_data() {
    // `paint::image_of`. What it asks of a descriptor is `check_image_descriptor`, which has tests
    // of its own beside it.
    let world = world_with_images();
    let pixels =
        |length| move || SerializableImageData::Raw(GenericSharedMemory::from_byte(0, length));
    for (name, update) in updates_with(pixels(48)) {
        assert_eq!(update_images(&world, vec![update]), Ok(()), "{name}");
    }
    for (name, update) in updates_with(pixels(47)) {
        assert!(update_images(&world, vec![update]).is_err(), "{name}");
    }

    // A bundle: each of its images.
    let bundle = |lengths: [usize; 2]| {
        let images = lengths.iter().zip(1..).map(|(length, key)| {
            (
                ImageKey::new(IdNamespace(3), key),
                small_image(),
                vec![0; *length],
            )
        });
        vec![ImageUpdate::AddImages(ImageBundle::new(images.collect()))]
    };
    assert_eq!(update_images(&world, bundle([48, 48])), Ok(()));
    assert!(update_images(&world, bundle([47, 48])).is_err());
    assert!(update_images(&world, bundle([48, 47])).is_err());

    // What carries no data. The painter looks at where the frame of an animation is.
    let without_data = vec![
        ImageUpdate::UpdateImageForAnimation(ADDED, small_image()),
        ImageUpdate::DeleteImage(ADDED),
    ];
    assert_eq!(update_images(&world, without_data), Ok(()));
}

#[test]
fn check_18_new_values_for_a_list_are_of_a_page_of_the_process_and_not_too_many() {
    // `paint::check`.
    let world = world();
    let values = |pipeline_id, count: usize| PaintMessage::UpdateProperties {
        webview_id: world.webview,
        pipeline_id,
        list_number: 1,
        update: PropertyUpdate {
            opacities: vec![(0, 0.5); count],
            ..Default::default()
        },
    };
    assert_eq!(
        painting(&world, values(world.page, MOST_PROPERTY_UPDATES)),
        Ok(())
    );
    assert!(
        painting(&world, values(world.page, MOST_PROPERTY_UPDATES + 1)).is_err(),
        "more values than a message may name"
    );
    assert!(
        painting(&world, values(world.foreign_page, 1)).is_err(),
        "the page of another process"
    );
}

#[test]
fn check_18_a_painting_message_names_only_the_pages_of_the_process() {
    // `paint::check`.
    let world = world();
    let own_painter = PainterId::from(world.webview);
    let foreign_painter = PainterId::from(world.foreign_webview);
    let epoch = Epoch(1);
    let made = PipelineId::new();
    let numbered = |pipeline: PipelineId| WebRenderPipelineId::from(pipeline);

    // A web view and a pipeline.
    assert_eq!(
        painting(
            &world,
            PaintMessage::UpdateEpoch {
                webview_id: world.webview,
                pipeline_id: world.page,
                epoch
            }
        ),
        Ok(())
    );
    assert_eq!(
        painting(
            &world,
            PaintMessage::UpdateEpoch {
                webview_id: world.webview,
                pipeline_id: made,
                epoch
            }
        ),
        Ok(()),
        "an iframe that the process made"
    );
    assert!(
        painting(
            &world,
            PaintMessage::UpdateEpoch {
                webview_id: world.webview,
                pipeline_id: world.foreign_page,
                epoch
            }
        )
        .is_err(),
        "the page of another process"
    );
    assert!(
        painting(
            &world,
            PaintMessage::UpdateEpoch {
                webview_id: world.foreign_webview,
                pipeline_id: world.page,
                epoch
            }
        )
        .is_err(),
        "another window"
    );
    assert_eq!(
        painting(
            &world,
            PaintMessage::SendInitialTransaction(world.webview, numbered(world.page))
        ),
        Ok(())
    );
    assert!(
        painting(
            &world,
            PaintMessage::SendInitialTransaction(world.webview, numbered(world.foreign_page))
        )
        .is_err()
    );
    assert!(
        painting(
            &world,
            PaintMessage::SendInitialTransaction(world.webview, WebRenderPipelineId(0, 0))
        )
        .is_err(),
        "a number that no page has, and that cannot be one (it must not panic)"
    );
    assert_eq!(
        painting(
            &world,
            PaintMessage::GenerateImageKeysForPipeline(world.webview, world.page, 1)
        ),
        Ok(())
    );
    assert!(
        painting(
            &world,
            PaintMessage::GenerateImageKeysForPipeline(world.foreign_webview, world.page, 1)
        )
        .is_err()
    );

    // A web view, and nothing else of it.
    let delta = webrender_api::units::LayoutVector2D::zero();
    assert_eq!(
        painting(
            &world,
            PaintMessage::ScrollViewportByKey(world.webview, delta, false, 1)
        ),
        Ok(())
    );
    assert!(
        painting(
            &world,
            PaintMessage::ScrollViewportByKey(world.foreign_webview, delta, false, 1)
        )
        .is_err()
    );

    // A node of a pipeline of a web view.
    let node = |page: PipelineId| webrender_api::ExternalScrollId(0, page.into());
    let by_key =
        |view, page| PaintMessage::ScrollNodeByKey(view, page, node(page), delta, false, 1);
    let smooth = |view, page| PaintMessage::SmoothScrollNode(view, page, node(page), delta, 1);
    let stop = |view, page| PaintMessage::StopScrollGlide(view, page, node(page), delta);
    assert_eq!(painting(&world, stop(world.webview, world.page)), Ok(()));
    assert!(painting(&world, stop(world.foreign_webview, world.page)).is_err());
    assert!(painting(&world, stop(world.webview, world.foreign_page)).is_err());
    assert_eq!(painting(&world, by_key(world.webview, world.page)), Ok(()));
    assert_eq!(painting(&world, smooth(world.webview, world.page)), Ok(()));
    assert!(painting(&world, by_key(world.foreign_webview, world.page)).is_err());
    assert!(painting(&world, smooth(world.foreign_webview, world.page)).is_err());
    assert!(painting(&world, by_key(world.webview, world.foreign_page)).is_err());
    assert!(painting(&world, smooth(world.webview, world.foreign_page)).is_err());

    // A node of another page than the one that the message names.
    let (page, other) = (world.page, node(world.foreign_page));
    let to_offset =
        |node| PaintMessage::ScrollNodeToOffset(world.webview, numbered(page), delta, node);
    assert_eq!(painting(&world, to_offset(node(page))), Ok(()));
    assert!(painting(&world, to_offset(other)).is_err());
    for foreign in [
        PaintMessage::ScrollNodeByKey(world.webview, page, other, delta, false, 1),
        PaintMessage::SmoothScrollNode(world.webview, page, other, delta, 1),
        PaintMessage::StopScrollGlide(world.webview, page, other, delta),
    ] {
        assert!(painting(&world, foreign).is_err());
    }

    // A painter.
    assert_eq!(
        painting(&world, PaintMessage::GenerateFrame(vec![own_painter])),
        Ok(())
    );
    assert!(
        painting(
            &world,
            PaintMessage::GenerateFrame(vec![own_painter, foreign_painter])
        )
        .is_err()
    );
    assert!(
        painting(
            &world,
            PaintMessage::UpdateImages(foreign_painter, Default::default())
        )
        .is_err()
    );
    assert_eq!(
        painting(
            &world,
            PaintMessage::UpdateImages(own_painter, Default::default())
        ),
        Ok(())
    );

    // What only the first process sends.
    assert!(
        painting(
            &world,
            PaintMessage::SetThrottled(world.webview, world.page, true)
        )
        .is_err()
    );
    assert!(
        painting(
            &world,
            PaintMessage::ChangeRunningAnimationsState(
                world.webview,
                world.page,
                AnimationState::NoAnimationsPresent
            )
        )
        .is_err()
    );
}

#[test]
fn check_13_a_number_that_the_constellation_put_into_another_process_is_no_longer_the_makers() {
    // `ProcessRecord::give_away_pipeline`, `made_by_process`. The process made the number for an
    // iframe of its page; the constellation put the iframe's page where its site is, which is
    // another process. The process may not speak for the page from then on.
    let world = world();
    let epoch = Epoch(1);
    let made = PipelineId::new();
    let numbered = WebRenderPipelineId::from(made);
    let messages = |made: PipelineId| -> Vec<(&'static str, M)> {
        vec![
            ("TitleChanged", M::TitleChanged(made, "a".into())),
            ("PipelineExited", M::PipelineExited),
            ("DiscardDocument", M::DiscardDocument { left: true }),
            ("DiscardLeftPage", M::DiscardLeftPage),
            ("FireBeforeUnloadInFrames", M::FireBeforeUnloadInFrames),
            (
                "ReplaceHistoryState",
                M::ReplaceHistoryState(HistoryStateId::new(), own()),
            ),
        ]
    };
    let update = || PaintMessage::UpdateEpoch {
        webview_id: world.webview,
        pipeline_id: made,
        epoch,
    };

    // Until the constellation has put it anywhere, the iframe's page speaks through its parent.
    for (name, message) in messages(made) {
        let said = says_for(&world, world.webview, made, message);
        // The history message is for an address that the page was at: it is not, for a page that
        // the constellation has not put anywhere.
        if name != "ReplaceHistoryState" {
            assert_eq!(said, Ok(()), "{name} for a number that it made");
        }
    }
    assert_eq!(painting(&world, update()), Ok(()));

    // A page that the constellation put into this very process is not affected.
    world.record.give_away_pipeline(world.page);
    assert_eq!(says(&world, M::PipelineExited), Ok(()));

    world.record.give_away_pipeline(made);
    for (name, message) in messages(made) {
        let said = says_for(&world, world.webview, made, message);
        assert!(
            said.is_err(),
            "{name} for a page of another process: {said:?}"
        );
    }
    assert!(
        painting(&world, update()).is_err(),
        "painting: a page of another process"
    );
    assert!(
        painting(
            &world,
            PaintMessage::SendInitialTransaction(world.webview, numbered)
        )
        .is_err(),
        "painting, by WebRender's numbers"
    );

    // A new iframe's page is a number that the process has just made: not one that it gave away.
    assert!(
        says(
            &world,
            M::ScriptNewIFrame(iframe_load(
                world.page,
                world.webview,
                made,
                context(OWN_NAMESPACE, 40),
                url("about:blank")
            ))
        )
        .is_err()
    );
    // Another number of the process's own namespace is still its own.
    let another = PipelineId::new();
    assert_eq!(
        says_for(&world, world.webview, another, M::ActivateDocument),
        Ok(())
    );
}

#[test]
fn check_17_a_page_that_is_closed_or_that_nobody_put_anywhere_names_no_other_page() {
    // `constellation::check` (a page of the process that is closed), `check_named` (a page that
    // the constellation does not know), `ProcessRecord::holds_live_pipeline`.
    let world = world();
    let outside = world.foreign_page;
    let (origin_sender, _origin_receiver) =
        channel::<Option<servo_url::OriginSnapshot>>().expect("a channel");
    let (info_sender, _info_receiver) =
        channel::<Option<(BrowsingContextId, Option<PipelineId>)>>().expect("a channel");
    let asks = || -> Vec<(&'static str, M)> {
        vec![
            (
                "GetDocumentOrigin",
                M::GetDocumentOrigin(outside, origin_sender.clone()),
            ),
            (
                "GetBrowsingContextInfo",
                M::GetBrowsingContextInfo(outside, info_sender.clone()),
            ),
            (
                "FocusRemoteBrowsingContext",
                M::FocusRemoteBrowsingContext(
                    context(1, 20),
                    servo_constellation_traits::RemoteFocusOperation::Viewport,
                ),
            ),
        ]
    };

    // The gate: a page that the constellation put into the process, and a number that the process
    // made for an iframe that the constellation has not heard of yet (its messages come first).
    for (name, message) in asks() {
        assert_eq!(says(&world, message), Ok(()), "{name} for its own page");
    }
    let made = PipelineId::new();
    for (name, message) in asks() {
        assert_eq!(
            says_for(&world, world.webview, made, message),
            Ok(()),
            "{name} for an iframe that the process made"
        );
    }
    // A page that the constellation closed names nobody; and a message that names nobody is not
    // looked at.
    world.record.release_pipeline(world.page);
    for (name, message) in asks() {
        let said = says(&world, message);
        assert!(said.is_err(), "{name} for a closed page: {said:?}");
    }
    assert_eq!(says(&world, M::PipelineExited), Ok(()));
    // A number given away is another process's.
    world.record.give_away_pipeline(made);
    for (name, message) in asks() {
        let said = says_for(&world, world.webview, made, message);
        assert!(
            said.is_err(),
            "{name} for a page of another process: {said:?}"
        );
    }

    // The constellation: it does not know the page that sent the message. The named page being
    // unknown has no effect (`Closed`); the sender being unknown is a refusal.
    let message = |content| (world.webview, world.page, content);
    for (name, content) in asks() {
        assert!(
            constellation::check_named(&Closed, &message(content)).is_ok(),
            "{name}, a page that has closed"
        );
    }
    for (name, content) in asks() {
        assert!(
            constellation::check_named(&Stranger, &message(content)).is_err(),
            "{name}, a sender that the constellation does not know"
        );
    }
    // What names no page is not refused for it.
    assert!(constellation::check_named(&Stranger, &message(M::PipelineExited)).is_ok());
}

#[test]
fn check_17_a_number_that_the_process_made_is_judged_as_a_page_of_the_web_view_it_is_sent_for() {
    // `ProcessRecord::a_pipeline_of`, which `Constellation::named_pages_are_the_senders` uses for a
    // number that the constellation does not know yet (an iframe asks before it is introduced): the
    // page that the message is judged as sent by is one that the process holds in that web view,
    // and a web view of another window gives none, so that the process names nothing there.
    let world = world();
    let made = PipelineId::new();
    assert_eq!(world.record.a_pipeline_of(world.webview), Some(world.page));
    assert_eq!(world.record.a_pipeline_of(world.foreign_webview), None);
    // When the message names no web view of the process's (a placeholder): one page for each web
    // view that it holds, the lowest numbered.
    assert_eq!(world.record.a_pipeline_of_each_webview(), vec![world.page]);
    let in_another_window = pipeline(1, 9);
    world
        .record
        .hold_pipeline(in_another_window, world.foreign_webview, &own());
    world
        .record
        .hold_pipeline(pipeline(1, 10), world.webview, &own());
    assert_eq!(
        world.record.a_pipeline_of_each_webview(),
        vec![world.page, in_another_window]
    );
    world.record.release_pipeline(in_another_window);
    world.record.release_pipeline(pipeline(1, 10));
    assert!(!world.record.holds_live_pipeline(made));
    assert!(world.record.made_and_not_given_away(made));
    // A page that was put into another process is judged as nothing at all.
    world.record.give_away_pipeline(made);
    assert!(!world.record.made_and_not_given_away(made));
    // A page that the constellation closed names nothing.
    world.record.release_pipeline(world.page);
    assert_eq!(world.record.a_pipeline_of(world.webview), None);
}

#[test]
fn check_15_the_address_of_a_history_entry_is_of_an_origin_that_the_page_was_at() {
    // `ProcessRecord::may_change_history_to`, `may_navigate_to_fragment_of`. A process that holds
    // the bank's site (by a redirect, or because it holds a bank page) may not have its own page
    // say that it is at the bank's address, or at another origin of its own site.
    let world = world();
    let bank = url("https://www.bank.example/login");
    world.record.hold_url(&bank);
    let state = HistoryStateId::new();
    let fragment = || NavigationHistoryBehavior::Push;
    let login = url("http://login.own.example/");
    let other_scheme = url("https://www.own.example/page.html");
    let later = url("http://www.own.example/other#x");

    for (name, address) in [
        ("the bank's", bank.clone()),
        ("another origin of its own site", login),
        ("another scheme of its own origin", other_scheme),
    ] {
        for message in [
            M::PushHistoryState(state, address.clone(), own(), HistoryEntryKey::new()),
            M::ReplaceHistoryState(state, address.clone()),
        ] {
            let said = says(&world, message);
            assert!(said.is_err(), "{name} address: {said:?}");
        }
        let said = says(
            &world,
            M::NavigatedToFragment(address.clone(), fragment(), own(), None),
        );
        assert!(said.is_err(), "{name} address, a fragment: {said:?}");
    }

    // Its own origin: any address; a fragment of the address that it was at, and no other.
    assert_eq!(
        says(
            &world,
            M::PushHistoryState(state, later.clone(), own(), HistoryEntryKey::new())
        ),
        Ok(())
    );
    assert_eq!(says(&world, M::ReplaceHistoryState(state, later)), Ok(()));
    assert_eq!(
        says(
            &world,
            M::NavigatedToFragment(
                url("http://www.own.example/page.html#top"),
                fragment(),
                own(),
                None
            )
        ),
        Ok(())
    );
    assert!(
        says(
            &world,
            M::NavigatedToFragment(
                url("http://www.own.example/else.html#top"),
                fragment(),
                own(),
                None
            )
        )
        .is_err(),
        "a fragment of an address that the page was not at"
    );
    // ... until it has changed its history entry (the rule passed it on, so the page is there).
    let world_rule = std::sync::Arc::clone(&world.record);
    let pushed = url("http://www.own.example/pushed.html");
    let passed = constellation::rule(
        &world_rule,
        (
            world.webview,
            world.page,
            M::PushHistoryState(state, pushed, own(), HistoryEntryKey::new()),
        ),
    );
    assert!(passed.is_some());
    assert_eq!(
        says(
            &world,
            M::NavigatedToFragment(
                url("http://www.own.example/pushed.html#a"),
                fragment(),
                own(),
                None
            )
        ),
        Ok(())
    );
    // The address is the page's that sent the message, and no other page of the process is at it.
    let second = pipeline(1, 2);
    world.record.hold_pipeline(second, world.webview, &own());
    assert!(
        says_for(
            &world,
            world.webview,
            second,
            M::NavigatedToFragment(
                url("http://www.own.example/pushed.html#a"),
                fragment(),
                own(),
                None
            )
        )
        .is_err(),
        "an address that another page of the process went to"
    );
    // And the other way: the second page's own entry is its own, and the first page is not at it
    // (a record that noted every address for one page of the process would fail one of the two).
    let at_second = url("http://www.own.example/second.html");
    assert!(
        constellation::rule(
            &world_rule,
            (
                world.webview,
                second,
                M::PushHistoryState(state, at_second, own(), HistoryEntryKey::new())
            )
        )
        .is_some()
    );
    assert_eq!(
        says_for(
            &world,
            world.webview,
            second,
            M::NavigatedToFragment(
                url("http://www.own.example/second.html#b"),
                fragment(),
                own(),
                None
            )
        ),
        Ok(())
    );
    assert!(
        says(
            &world,
            M::NavigatedToFragment(
                url("http://www.own.example/second.html#b"),
                fragment(),
                own(),
                None
            )
        )
        .is_err(),
        "an address that another page of the process went to"
    );

    // A page that was redirected is at the address that the network's answer named, and at that
    // origin it may change its history entry.
    let redirected = url("http://www.own.example/final.html");
    world
        .record
        .hold_answer_for_pipeline(world.page, &redirected);
    assert_eq!(
        says(&world, M::ReplaceHistoryState(state, redirected)),
        Ok(())
    );
    // A page at `about:blank` (an iframe's first page) or `data:`, which have no origin to compare,
    // may change its history entry to its own address, with another fragment: that is all that the
    // standard lets it do. Not to any other address.
    let blank = pipeline(1, 3);
    world
        .record
        .hold_pipeline(blank, world.webview, &url("about:blank"));
    for address in ["about:blank", "about:blank#newhash"] {
        for message in [
            M::PushHistoryState(state, url(address), own(), HistoryEntryKey::new()),
            M::ReplaceHistoryState(state, url(address)),
        ] {
            assert_eq!(
                says_for(&world, world.webview, blank, message),
                Ok(()),
                "{address}"
            );
        }
    }
    assert!(
        says_for(
            &world,
            world.webview,
            blank,
            M::PushHistoryState(state, own(), own(), HistoryEntryKey::new())
        )
        .is_err(),
        "a page at about:blank is not at an address of the web"
    );
    assert!(
        says_for(
            &world,
            world.webview,
            blank,
            M::PushHistoryState(state, bank, own(), HistoryEntryKey::new())
        )
        .is_err()
    );
    // A page that nothing is known of (a number made and not put anywhere) has no address.
    assert!(
        says_for(
            &world,
            world.webview,
            PipelineId::new(),
            M::PushHistoryState(state, own(), own(), HistoryEntryKey::new())
        )
        .is_err()
    );
}

/// A body as a content process puts it into a load, saying that `report` is told of it.
fn body_saying(report: UnreadableReport) -> Option<RequestBody> {
    let (stream, _) = ipc_channel::ipc::channel().expect("a channel");
    let mut body = RequestBody::new(stream, BodySource::Object, None);
    body.set_unreadable_report(report);
    Some(body)
}

/// The report of the body that is in `message` once the gate has passed it on.
fn passed_report(world: &World, message: M) -> UnreadableReport {
    passed_body(world, message).unreadable_report()
}

/// The body that is in `message` once the gate has passed it on.
fn passed_body(world: &World, message: M) -> RequestBody {
    let passed = constellation::rule(&world.record, (world.webview, world.page, message));
    let load = match passed {
        Some((_, _, M::LoadUrl(load, ..))) => load,
        Some((_, _, M::ScriptLoadedURLInIFrame(load) | M::ScriptNewIFrame(load))) => load.load_data,
        Some((_, _, M::CreateAuxiliaryWebView(request))) => request.load_data,
        _ => panic!("the load was refused: {:?}", world.record.refusals()),
    };
    load.data.expect("a body")
}

/// Issue #835: whom a body says is told of it is not the process's to choose, in no message that
/// carries a load.
#[test]
fn a_process_cannot_say_whom_is_told_of_its_body() {
    let world = world();
    let victim = ProcessRecord::quiet("victim");
    let forged = victim.unreadable_report();
    let (sender, _receiver) = channel().expect("a channel");

    let mut load = load_of(own(), Some(world.page));
    load.data = body_saying(forged);
    let url_load = M::LoadUrl(load, NavigationHistoryBehavior::Push, Default::default());

    let mut iframe = iframe_load(
        world.page,
        world.webview,
        PipelineId::new(),
        BrowsingContextId::new(),
        url("about:blank"),
    );
    iframe.load_data.data = body_saying(forged);

    let mut opened = load_of(own(), Some(world.page));
    opened.data = body_saying(forged);
    let auxiliary = M::CreateAuxiliaryWebView(
        servo_constellation_traits::AuxiliaryWebViewCreationRequest {
            load_data: opened,
            opener_webview_id: world.webview,
            opener_pipeline_id: world.page,
            noopener: false,
            name: None,
            response_sender: sender,
        },
    );

    let messages = [url_load, M::ScriptNewIFrame(iframe), auxiliary];
    for (counted, message) in messages.into_iter().enumerate() {
        passed_report(&world, message).tell("not a message");
        assert_eq!(world.record.refused(), counted + 1);
        assert_eq!(victim.refused(), 0);
    }
}

/// Issue #835: a form that targets an iframe. The body goes from the page that wrote it to the
/// constellation, from there to the page that embeds the iframe, and back. It stays its writer's.
#[test]
fn a_body_that_is_carried_to_an_iframes_parent_keeps_its_writer() {
    let parent = world();
    let writer = ProcessRecord::quiet("writer");
    let victim = ProcessRecord::quiet("victim");
    let frame = context(OWN_NAMESPACE, 9);
    let mut load = load_of(own(), Some(parent.page));
    let (stream, writers_end) = ipc_channel::ipc::channel().expect("a channel");
    let mut body = RequestBody::new(stream, BodySource::Object, None);
    body.set_unreadable_report(writer.unreadable_report());
    load.data = Some(body);
    assert!(parent.record.carry_body(parent.page, frame, &load));

    let back = || {
        let mut loaded = iframe_load(parent.page, parent.webview, PipelineId::new(), frame, own());
        // What the parent writes in the body is not used.
        loaded.load_data.data = body_saying(victim.unreadable_report());
        passed_body(&parent, M::ScriptLoadedURLInIFrame(loaded))
    };
    let carried = back();
    carried
        .clone_stream()
        .lock()
        .as_ref()
        .expect("a stream")
        .send(BodyChunkRequest::Chunk)
        .expect("sent");
    assert!(
        writers_end
            .try_recv_timeout(Duration::from_secs(10))
            .is_ok(),
        "the body does not have the writer's stream"
    );
    carried.unreadable_report().tell("not a message");
    assert_eq!(writer.refused(), 1);
    assert_eq!(parent.record.refused(), 0);

    // It was carried once: the next body is the parent's own.
    back().unreadable_report().tell("not a message");
    assert_eq!(writer.refused(), 1);
    assert_eq!(parent.record.refused(), 1);
    assert_eq!(victim.refused(), 0);
}

/// A load with a body, and the end that the body's writer reads: it sees the channel close when
/// nothing holds the body any more.
fn load_with_a_stream(parent: PipelineId) -> (LoadData, IpcReceiver<BodyChunkRequest>) {
    let (stream, writers_end) = ipc_channel::ipc::channel().expect("a channel");
    let mut load = load_of(own(), Some(parent));
    load.data = Some(RequestBody::new(stream, BodySource::Object, None));
    (load, writers_end)
}

fn is_closed_for_its_writer(writers_end: &IpcReceiver<BodyChunkRequest>) -> bool {
    matches!(
        writers_end.try_recv_timeout(Duration::from_millis(100)),
        Err(TryRecvError::IpcError(IpcError::Disconnected))
    )
}

/// The first process lets go of the bodies it keeps when the page they are kept for goes, and when
/// the process goes.
#[test]
fn a_kept_body_is_let_go_with_its_page_and_its_process() {
    // A world takes the namespace of its thread, so each of the two cases has its own.
    for closes in [false, true] {
        thread::spawn(move || a_kept_body_is_let_go(closes))
            .join()
            .expect("the case passes");
    }
}

fn a_kept_body_is_let_go(closes: bool) {
    let world = world();
    let (of_the_page, pages_writer) = load_with_a_stream(world.page);
    let (for_an_iframe, iframes_writer) = load_with_a_stream(world.page);
    world.record.name_navigation(world.page, &of_the_page);
    assert!(
        world
            .record
            .carry_body(world.page, context(OWN_NAMESPACE, 9), &for_an_iframe)
    );
    drop((of_the_page, for_an_iframe));
    assert!(!is_closed_for_its_writer(&pages_writer), "not kept");
    assert!(!is_closed_for_its_writer(&iframes_writer), "not kept");

    if closes {
        world.record.close();
    } else {
        world.record.release_pipeline(world.page);
    }
    assert!(
        is_closed_for_its_writer(&pages_writer),
        "the page's body is kept, closed: {closes}"
    );
    assert!(
        is_closed_for_its_writer(&iframes_writer),
        "the iframe's body is kept, closed: {closes}"
    );
}

/// A process that does not send the bodies for its iframes back cannot make the first process keep
/// more and more of them: over the bound the constellation is told not to send the load.
#[test]
fn only_so_many_bodies_are_kept_for_iframes() {
    let world = world();
    let frame = context(OWN_NAMESPACE, 9);
    let (load, _writers_end) = load_with_a_stream(world.page);
    for _ in 0..64 {
        assert!(world.record.carry_body(world.page, frame, &load));
    }
    let (over, overs_writer) = load_with_a_stream(world.page);
    assert!(!world.record.carry_body(world.page, frame, &over));
    drop(over);
    assert!(is_closed_for_its_writer(&overs_writer), "it was kept");
    // A load with no body is sent as ever.
    assert!(
        world
            .record
            .carry_body(world.page, frame, &load_of(own(), Some(world.page)))
    );
    world.record.release_pipeline(world.page);
    assert!(world.record.carry_body(world.page, frame, &load));
}

/// A load without a body, as the parent is sent a `javascript:` URL, takes none of the places.
#[test]
fn a_load_without_a_body_takes_no_place() {
    let world = world();
    let frame = context(OWN_NAMESPACE, 9);
    let without = load_of(own(), Some(world.page));
    for _ in 0..65 {
        assert!(world.record.carry_body(world.page, frame, &without));
    }
    let (load, _writers_end) = load_with_a_stream(world.page);
    assert!(world.record.carry_body(world.page, frame, &load));
}

/// Issue #844: a new page takes back that a process was told to end. A page that is being closed
/// makes none, or a process could keep itself. It is no refusal: an honest page may try while it
/// unloads.
#[test]
fn check_50_a_page_that_is_being_closed_makes_no_new_page() {
    let world = world();
    let (sender, receiver) = channel().expect("a channel");
    let iframe = || {
        M::ScriptNewIFrame(iframe_load(
            world.page,
            world.webview,
            PipelineId::new(),
            BrowsingContextId::new(),
            url("about:blank"),
        ))
    };
    let navigated_iframe = || {
        M::ScriptLoadedURLInIFrame(iframe_load(
            world.page,
            world.webview,
            PipelineId::new(),
            BrowsingContextId::new(),
            own(),
        ))
    };
    let auxiliary = || {
        M::CreateAuxiliaryWebView(
            servo_constellation_traits::AuxiliaryWebViewCreationRequest {
                load_data: load_of(own(), Some(world.page)),
                opener_webview_id: world.webview,
                opener_pipeline_id: world.page,
                noopener: false,
                name: None,
                response_sender: sender.clone(),
            },
        )
    };
    let navigation = || {
        M::LoadUrl(
            load_of(own(), Some(world.page)),
            NavigationHistoryBehavior::Push,
            Default::default(),
        )
    };
    let traversal = || {
        M::TraverseHistory(SessionHistoryTraversalRequest::new(
            world.webview,
            TraversalDirection::Back(1),
            HistoryTraversalSource::Script,
        ))
    };
    let passes = |message| {
        let said = (world.webview, world.page, message);
        constellation::rule(&world.record, said).is_some()
    };

    // While the page is open, all of them pass (the control).
    assert!(passes(iframe()));
    assert!(passes(navigated_iframe()));
    assert!(passes(auxiliary()));
    assert!(passes(navigation()));
    assert!(passes(traversal()));

    world.record.close_pipeline(world.page);
    assert!(!passes(iframe()));
    assert!(!passes(navigated_iframe()));
    assert!(!passes(auxiliary()));
    assert!(
        receiver.recv().expect("an answer").is_none(),
        "the page waits for a window for ever"
    );
    assert!(!passes(navigation()));
    assert!(!passes(traversal()));
    assert_eq!(world.record.refused(), 0);
    assert!(world.record.why_to_end(Duration::ZERO).is_some());
}

#[test]
fn check_21_a_history_entry_names_no_state_of_another_process() {
    // `constellation::check`: the constellation reads the state that an entry names.
    let world = world();
    // A number that no other test of this file makes: the states are one list for all of them.
    let taken = HistoryStateId {
        namespace_id: PipelineNamespaceId(OWN_NAMESPACE),
        index: servo_base::id::Index::new(4_000_000).expect("an index"),
    };
    assert!(ProcessRecord::quiet("holder").claim_history_state(taken));
    let elsewhere = HistoryStateId {
        namespace_id: PipelineNamespaceId(OWN_NAMESPACE + 1),
        index: servo_base::id::Index::new(4_000_001).expect("an index"),
    };
    for state in [taken, elsewhere] {
        for message in [
            M::PushHistoryState(state, own(), own(), HistoryEntryKey::new()),
            M::ReplaceHistoryState(state, own()),
        ] {
            assert!(says(&world, message).is_err(), "{state:?}");
        }
    }
    let new = HistoryStateId::new();
    assert_eq!(
        says(
            &world,
            M::PushHistoryState(new, own(), own(), HistoryEntryKey::new())
        ),
        Ok(())
    );
}

#[test]
fn check_8_a_load_that_says_a_person_made_it_is_refused() {
    // Only the constellation says so: `constellation::load_data`.
    let world = world();
    let mut load = load_of(own(), Some(world.page));
    let message = |load: &LoadData| {
        M::LoadUrl(
            load.clone(),
            NavigationHistoryBehavior::Push,
            Default::default(),
        )
    };
    assert_eq!(says(&world, message(&load)), Ok(()));
    load.user_navigation = true;
    assert!(says(&world, message(&load)).is_err());
}

#[test]
fn check_8_only_a_page_that_a_person_loaded_says_a_person_asked() {
    // `resource::only_a_person_says_a_person_asked`.
    let world = world();
    let asked_as_a_person = |mode: net_traits::request::RequestMode| {
        let (mut message, _) = a_navigation_of(&world, world.page, own());
        if let net_traits::CoreResourceMsg::Fetch(builder, _) = &mut message {
            builder.user_navigation = true;
            builder.mode = mode;
        }
        preck_broker::resource::rule(&world.record, message).is_some()
    };
    let navigate = net_traits::request::RequestMode::Navigate;
    let mut load = load_of(own(), None);

    // A load that a page made.
    world.record.name_navigation(world.page, &load);
    assert!(!asked_as_a_person(navigate.clone()));

    load.user_navigation = true;
    world.record.name_navigation(world.page, &load);
    assert!(!asked_as_a_person(net_traits::request::RequestMode::NoCors));
    assert!(asked_as_a_person(navigate.clone()));

    // The same page number with a load of a page again.
    load.user_navigation = false;
    world.record.name_navigation(world.page, &load);
    assert!(!asked_as_a_person(navigate));
}

/// A frame that the page of `world` makes, as the process says it, with the origin `origin`.
fn blank_frame(
    world: &World,
    parent: PipelineId,
    origin: &ServoUrl,
    at: &str,
    sandboxing: SandboxingFlagSet,
) -> PipelineId {
    let made = PipelineId::new();
    let mut frame = iframe_load(
        parent,
        world.webview,
        made,
        context(OWN_NAMESPACE, made.index.0.get()),
        url(at),
    );
    frame.load_data.load_origin =
        LoadOrigin::Script(MutableOrigin::new(origin.origin()).snapshot());
    frame.info.target_snapshot_params.sandboxing_flags = sandboxing;
    assert!(
        constellation::rule(
            &world.record,
            (world.webview, parent, M::ScriptNewIFrame(frame))
        )
        .is_some()
    );
    made
}

/// A page that the constellation makes itself, in a frame of `maker` or as its window, and notes
/// (`ProcessRecord::note_blank_page`).
fn noted_by_the_constellation(world: &World, maker: PipelineId, page: PipelineId, at: &str) {
    let mut load = load_of(url(at), Some(maker));
    load.load_origin = LoadOrigin::Script(MutableOrigin::new(own().origin()).snapshot());
    world
        .record
        .note_blank_page(page, maker, &load, SandboxingFlagSet::empty());
}

/// What the page `page` says when it changes its history entry to `address`.
fn replaces(world: &World, page: PipelineId, address: &ServoUrl) -> Result<(), String> {
    let message = M::ReplaceHistoryState(HistoryStateId::new(), address.clone());
    says_for(world, world.webview, page, message)
}

fn goes_to_fragment(world: &World, page: PipelineId, address: &str) -> Result<(), String> {
    let message =
        M::NavigatedToFragment(url(address), NavigationHistoryBehavior::Push, own(), None);
    says_for(world, world.webview, page, message)
}

#[test]
fn check_15_a_blank_page_that_document_open_gave_its_makers_address_may_say_it() {
    // `ProcessRecord::note_blank_page`, `own_addresses`, `lent_addresses` (#1410). No message
    // says that `document.open()` was called: the first process knows who made the blank page.
    let world = world();
    let none = SandboxingFlagSet::empty();
    let frame = blank_frame(&world, world.page, &own(), "about:blank", none);
    // A frame in that frame, navigated to `about:srcdoc`: the constellation says that one.
    let inner = PipelineId::new();
    noted_by_the_constellation(&world, frame, inner, "about:srcdoc");
    let opened = url("http://www.own.example/page.html");
    let elsewhere = url("http://www.own.example/elsewhere");

    // Before the constellation has put the frame into the process: its script runs on.
    assert_eq!(replaces(&world, frame, &opened), Ok(()));
    assert_eq!(replaces(&world, inner, &opened), Ok(()));
    assert_eq!(
        goes_to_fragment(&world, frame, "http://www.own.example/page.html#a"),
        Ok(())
    );
    // An entry that was passed on then is still the page's afterwards.
    assert!(
        constellation::rule(
            &world.record,
            (
                world.webview,
                frame,
                M::PushHistoryState(
                    HistoryStateId::new(),
                    elsewhere.clone(),
                    own(),
                    HistoryEntryKey::new()
                )
            )
        )
        .is_some()
    );

    for page in [frame, inner] {
        world.record.hold_frame(world.page, page);
        world
            .record
            .hold_pipeline_as(page, world.webview, &url("about:blank"), true, true);
        assert_eq!(replaces(&world, page, &opened), Ok(()));
        assert_eq!(replaces(&world, page, &elsewhere), Ok(()));
    }
    assert_eq!(
        goes_to_fragment(&world, frame, "http://www.own.example/elsewhere#a"),
        Ok(())
    );

    // A window that the page opened, which the constellation says.
    let popup = pipeline(1, 40);
    noted_by_the_constellation(&world, world.page, popup, "about:blank");
    world
        .record
        .hold_pipeline(popup, world.webview, &url("about:blank"));
    assert_eq!(replaces(&world, popup, &opened), Ok(()));
}

#[test]
fn check_15_a_blank_page_is_noted_only_for_a_maker_that_the_record_knows() {
    let world = world();
    let none = SandboxingFlagSet::empty();
    // The gate passes on a frame whose parent is a number of the process's own that no page has;
    // the constellation drops it, and nothing would release a note of it.
    let ghost = pipeline(OWN_NAMESPACE, 9999);
    let frame = blank_frame(&world, ghost, &own(), "about:blank", none);
    assert!(goes_to_fragment(&world, frame, "about:blank#a").is_err());
}

/// Issue #1489: the constellation says what a page is sandboxed with, and a new frame in it has
/// that too, also when the process states nothing.
#[test]
fn check_15_a_new_frame_has_the_sandboxing_flags_of_the_page_around_it() {
    // `ProcessRecord::sandboxing_of`, added in `constellation::rule`.
    let world = world();
    let none = SandboxingFlagSet::empty();
    let scripts = SandboxingFlagSet::SANDBOXED_SCRIPTS_BROWSING_CONTEXT_FLAG;
    let sandboxed_origin = SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG;
    let frame_in_a_page_with = |index, sandboxing| {
        let page = pipeline(1, index);
        world
            .record
            .hold_page(page, world.webview, &own(), true, true, sandboxing);
        blank_frame(&world, page, &own(), "about:blank", none)
    };

    let refused = replaces(
        &world,
        frame_in_a_page_with(50, scripts | sandboxed_origin),
        &own(),
    );
    assert!(
        refused.is_err(),
        "a frame in a page with a sandboxed origin"
    );
    // An honest process: a sandbox that leaves the page its origin leaves the frame its own.
    for (index, sandboxing) in [(51, none), (52, scripts)] {
        let frame = frame_in_a_page_with(index, sandboxing);
        assert_eq!(replaces(&world, frame, &own()), Ok(()), "{sandboxing:?}");
    }
    assert_eq!(world.record.refused(), 0);
}

#[test]
fn check_15_a_record_notes_only_so_many_blank_pages_and_the_oldest_makes_room() {
    let world = world();
    let frames: Vec<PipelineId> = (0..=MOST_BLANK_PAGES)
        .map(|_| {
            let frame = PipelineId::new();
            noted_by_the_constellation(&world, world.page, frame, "about:blank");
            frame
        })
        .collect();
    assert!(replaces(&world, frames[0], &own()).is_err());
    assert_eq!(replaces(&world, frames[1], &own()), Ok(()));
    assert_eq!(replaces(&world, frames[MOST_BLANK_PAGES], &own()), Ok(()));
}

#[test]
fn check_15_a_blank_page_is_given_no_address_but_one_of_its_origin_from_its_maker() {
    let world = world();
    let none = SandboxingFlagSet::empty();
    let bank = url("https://www.bank.example/login");
    world.record.hold_url(&bank);
    let refused = |page, address: &ServoUrl, what: &str| {
        let said = replaces(&world, page, address);
        assert!(said.is_err(), "{what}: {said:?}");
    };

    let frame = blank_frame(&world, world.page, &own(), "about:blank", none);
    refused(frame, &bank, "an address that its maker is not at");
    refused(
        frame,
        &url("http://login.own.example/"),
        "another origin of its maker's site",
    );
    assert!(goes_to_fragment(&world, frame, "http://www.own.example/other#a").is_err());

    // The process states the origin of a new frame: it gets the maker's addresses of that origin,
    // and the maker has none of the bank's.
    let claims = blank_frame(&world, world.page, &bank, "about:blank", none);
    refused(claims, &bank, "a frame said to be of the bank's origin");
    refused(claims, &own(), "a frame of another origin than its maker's");
    // ... and a frame in that one is not given what is above a page of another origin.
    let below = blank_frame(&world, claims, &own(), "about:blank", none);
    refused(below, &own(), "below a page of another origin");

    let sandboxed = blank_frame(
        &world,
        world.page,
        &own(),
        "about:blank",
        SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG,
    );
    refused(sandboxed, &own(), "a frame with a sandboxed origin");
    let not_blank = PipelineId::new();
    noted_by_the_constellation(&world, world.page, not_blank, "data:text/html,a");
    refused(not_blank, &own(), "a frame that does not begin blank");
    let no_one = PipelineId::new();
    refused(no_one, &own(), "a number that no frame was made with");

    // Another page of the process is nobody's maker, so its address is not lent.
    let second = pipeline(1, 2);
    world.record.hold_pipeline(second, world.webview, &bank);
    refused(frame, &bank, "the address of another page of the process");

    // Gone with the maker, and with the number when another process is given the page.
    let given = blank_frame(&world, world.page, &own(), "about:blank", none);
    world.record.give_away_pipeline(given);
    refused(given, &own(), "a page of another process");
    world.record.release_pipeline(world.page);
    refused(frame, &own(), "a frame whose maker is gone");
}

/// A constellation that sent one script, and one question for a PDF, to one page. Nothing else is
/// asked of it.
struct Asked {
    page: PipelineId,
    evaluation: JavaScriptEvaluationId,
}

impl Pages for Asked {
    fn pipeline_in_process_or_above(&self, _: PipelineId, _: PipelineId) -> Option<bool> {
        None
    }
    fn browsing_context_in_group(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        None
    }
    fn iframe_in_process_of(&self, _: PipelineId, _: BrowsingContextId) -> Option<bool> {
        None
    }
    fn is_top_level_page(&self, _: PipelineId) -> Option<bool> {
        None
    }
    fn knows_page(&self, pipeline: PipelineId) -> bool {
        pipeline == self.page
    }
    fn is_being_closed(&self, _: PipelineId) -> bool {
        false
    }
    fn was_asked_to_evaluate(
        &self,
        source: PipelineId,
        evaluation: JavaScriptEvaluationId,
    ) -> Option<bool> {
        self.knows_page(source)
            .then_some(evaluation == self.evaluation)
    }
    fn was_asked_for_pdf(&self, source: PipelineId, request: PdfRequestId) -> Option<bool> {
        // The same number as the script's, so that one `Asked` serves both.
        self.knows_page(source)
            .then_some(request.0 == self.evaluation.0)
    }
}

#[test]
fn check_61_the_answer_of_a_script_that_was_not_asked_for_is_refused_and_counted() {
    // `constellation::check_named`, `Pages::was_asked_to_evaluate`.
    let world = world();
    let pages = Asked {
        page: world.page,
        evaluation: JavaScriptEvaluationId(1),
    };
    let passes = |sender, number| {
        let answer =
            M::FinishJavaScriptEvaluation(JavaScriptEvaluationId(number), Ok(JSValue::Undefined));
        let message = (world.webview, sender, answer);
        constellation::rule_named(&world.record, &pages, message).is_some()
    };
    assert!(passes(world.page, 1));
    // A page that has gone: the constellation does not use its late answer.
    let gone = pipeline(1, 2);
    world.record.hold_pipeline(gone, world.webview, &own());
    world.record.release_pipeline(gone);
    assert!(passes(gone, 1));
    // Nor is it counted when its number is no longer pending.
    assert!(passes(gone, 3));
    assert_eq!(world.record.refused(), 0);
    assert!(!passes(world.page, 2));
    assert_eq!(world.record.refused(), 1);
    // A number of the process's own that no page has had, pending or not.
    let made_up = pipeline(OWN_NAMESPACE, 7);
    assert!(!passes(made_up, 1));
    assert_eq!(world.record.refused(), 2);
    assert!(!passes(made_up, 3));
    assert_eq!(world.record.refused(), 3);
}

fn answer_of_a_pdf(number: usize, bytes: usize) -> M {
    let pdf = GenericSharedMemory::from_byte(b'%', bytes);
    M::FinishSaveAsPdf(PdfRequestId(number), Ok(pdf))
}

#[test]
fn check_71_a_pdf_that_was_not_asked_for_is_refused_and_counted() {
    // `constellation::check_named`, `Pages::was_asked_for_pdf`.
    let world = world();
    let pages = Asked {
        page: world.page,
        evaluation: JavaScriptEvaluationId(1),
    };
    let passes = |sender, number| {
        let message = (world.webview, sender, answer_of_a_pdf(number, 8));
        constellation::rule_named(&world.record, &pages, message).is_some()
    };
    assert!(passes(world.page, 1));
    // A page that has gone: the constellation does not use its late answer.
    let gone = pipeline(1, 2);
    world.record.hold_pipeline(gone, world.webview, &own());
    world.record.release_pipeline(gone);
    assert!(passes(gone, 1));
    assert_eq!(world.record.refused(), 0);
    assert!(!passes(world.page, 2));
    assert_eq!(world.record.refused(), 1);
    // A number of the process's own that no page has had.
    assert!(!passes(pipeline(OWN_NAMESPACE, 7), 1));
    assert_eq!(world.record.refused(), 2);
}

#[test]
fn check_71_a_pdf_over_the_limit_is_refused_and_the_question_still_answered() {
    // `constellation::the_pdf_is_within_bounds`.
    let world = world();
    let passed_on = |bytes| {
        let message = (world.webview, world.page, answer_of_a_pdf(1, bytes));
        match constellation::rule(&world.record, message) {
            Some((_, _, M::FinishSaveAsPdf(_, result))) => result.map(|pdf| pdf.len()),
            other => panic!("not passed on: {:?}", other.is_some()),
        }
    };
    assert_eq!(passed_on(MOST_PDF_BYTES), Ok(MOST_PDF_BYTES));
    assert_eq!(world.record.refused(), 0);
    assert_eq!(passed_on(MOST_PDF_BYTES + 1), Err(PdfError::TooLarge));
    assert_eq!(world.record.refused(), 1);
}
