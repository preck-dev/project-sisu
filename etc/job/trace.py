#!/usr/bin/env python3

# Copyright (c) Preck.Dev
"""Temporary timing lines for issue #2831 (T2357 lines). Run in the checkout. Not for a pull request.

The way of one picture with a process for each site: Paint sends the scroll place (P-scroll), the
constellation passes it on (C-scroll), script takes it (S-scroll), renders (S-render), layout builds
(L-begin, L-end) and sends (L-sent), the broker hears of it (B-queued), has its data (B-data) and has
checked it (B-read), painting takes it (P-got, P-install) and draws it (P-render).
"""
import pathlib


def edit(path, old, new, count=1):
    p = pathlib.Path(path)
    s = p.read_text()
    assert s.count(old) == count, (path, old, s.count(old))
    p.write_text(s.replace(old, new))


def line(kind, fmt="", args=""):
    # Wall clock in microseconds, so that all processes share one.
    return (
        'eprintln!("T2357 {} ' + kind + fmt + '", std::time::SystemTime::now()'
        ".duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros())" + args + ");"
    )


def before(path, anchor, text, count=1):
    edit(path, anchor, text + "\n" + anchor, count)


def after(path, anchor, text, count=1):
    edit(path, anchor, anchor + text + "\n", count)


L = "components/layout/layout_impl.rs"
after(L, "            .set_all_scroll_offsets(scroll_states);\n",
      "if let Some(at) = scroll_states.get(&self.id.root_scroll_id()) { " + line("L-offset", " y={}", ", at.y") + " }")
before(L, "        let built_display_list = DisplayListBuilder::build(\n",
       "let trace_started = Instant::now();\n" + line("L-begin", " cut={}",
       ", self.last_list.cuts_next(gliding)"))
before(L, "        if send {\n            self.paint_api.send_display_list(\n",
       line("L-end", " epoch={} send={} us={}",
            ", stacking_context_tree.paint_info.epoch.0, send, trace_started.elapsed().as_micros()")
       + "\nlet trace_bytes = (payload.items_data.len(), payload.spatial_tree.len());\nlet trace_send = Instant::now();")
before(L, "        } else {\n            debug!(\"The display list is not sent: it is the same as the last one\");\n",
       line("L-sent", " items={} tree={} us={}",
            ", trace_bytes.0, trace_bytes.1, trace_send.elapsed().as_micros()"))

W = "components/paint/webview_renderer.rs"
after(W, "        offsets.retain(|&node, _| node == scrolled_node);\n",
      "if let Some(at) = offsets.get(&scrolled_node) { " + line("P-scroll", " y={}", ", at.y") + " }")

P = "components/paint/painter.rs"
after(P, "        details.list_number = display_list_info.list_number;\n",
      line("P-install", " epoch={}", ", display_list_info.epoch.0"))
after(P, "            self.drawing.guard(|| renderer.update());\n        }\n",
      """        // What this picture shows: the list that the renderer holds, and where.
        if let Some(renderer) = self.webrender_renderer.as_ref() {
            for webview_renderer in self.webview_renderers.values() {
                for (id, details) in webview_renderer.pipelines.iter() {
                    let root = webrender_api::ExternalScrollId(0, (*id).into());
                    if let Some(epoch) = renderer.current_epoch(self.webrender_document, (*id).into()) &&
                        let Some(at) = details.scroll_tree.scroll_offsets().get(&root)
                    {
                        """ + line("P-render", " epoch={} y={}", ", epoch.0, at.y") + """
                    }
                }
            }
        }""")

S = "components/script/event_loop/script_thread.rs"
before(S, "        while let Some(message) = sequential.pop_front() {",
       "let trace_messages = sequential.len();\n" + line("S-batch", " n={}", ", trace_messages"))
before(S, "        debug!(\"Done processing messages\");\n", line("S-handled", " n={}", ", trace_messages"))
before(S, "                self.handle_set_scroll_states(pipeline_id, scroll_states)\n", line("S-scroll"))
after(S, "        self.needs_rendering_update.store(false, Ordering::Relaxed);\n", line("S-render"))

C = "components/constellation/constellation.rs"
after(C, "scroll_states: ScrollStateUpdate) {\n", line("C-scroll"))

B = "preck/broker/src/paint.rs"
after(B, "                if matches!(message, PaintMessage::SendDisplayList { .. }) {\n", line("B-queued"))
edit(B, "    let message = with_its_data(record, message, unreadable);\n",
     "    let trace_list = descriptors.is_some().then(std::time::Instant::now);\n"
     "    let message = with_its_data(record, message, unreadable);\n"
     "    if let Some(trace_list) = trace_list {\n        "
     + line("B-read", " us={}", ", trace_list.elapsed().as_micros()") + "\n    }\n")
after(B, "        .map_err(|error| lost(\"data\", error))\n        .ok()?;\n", line("B-data"))

M = "components/paint/paint.rs"
after(M, "                display_list_data,\n                display_list_depth,\n            } => {\n", line("P-got"))

# The way of one tick of requestAnimationFrame: the painter asks (P-tick), script hears it (S-tick),
# updates the rendering (S-update to S-updated) and runs the page's callbacks in it (S-raf to S-rafd).
R = "components/paint/refresh_driver.rs"
before(R, "        // Request new animation frames from all animating WebViews.\n", line("P-tick"))
after(S, "            ScriptThreadMessage::TickAllAnimations(_webviews) => {\n", line("S-tick"))
after(S, "        self.last_render_opportunity_time.set(Some(Instant::now()));\n", line("S-update"))
before(S, "        self.last_rendering_ended.set(Some(Instant::now()));\n", line("S-updated"))
before(S, "                document.run_the_animation_frame_callbacks(cx);\n", line("S-raf"))
after(S, "                document.run_the_animation_frame_callbacks(cx);\n", line("S-rafd"))

# Where a message to a content process waits: queued for the port's writer (G-queue), written by it
# (G-write to G-wrote), heard by the process's router thread (R-recv).
A = "preck/broker/src/answers.rs"
after(A, "        let lone = measured.lone;\n        let queued = self.outbox.enqueue(\n",
      "            {\n                " + line("G-queue", " port={}", ", self.outbox.what") + "\n"
      "                let what = self.outbox.what;\n            Box::new(move || {\n"
      "                " + line("G-write", " port={}", ", what"))
edit(A, "\n            Box::new(move || {\n                // A process that is gone, that closed its port",
     "\n                // A process that is gone, that closed its port")
before(A, "            }),\n            measured.bytes,\n", "                " + line("G-wrote", " port={}", ", what"))
edit(A, "            }),\n            measured.bytes,\n", "            })\n            },\n            measured.bytes,\n")

G = "components/shared/base/generic_channel/mod.rs"
before(G, "                        let _ = crossbeam_sender_clone.send(message.map_err(|e| e.into()));\n",
       "if std::any::type_name::<T>().contains(\"ScriptThreadMessage\") { " + line("R-recv") + " }")

# The window: a picture of it is shown (W-show) or left out as too early (W-left).
Q = "preck/shell/src/pace.rs"
before(Q, "        crate::screen::shown(window);\n        return true;\n", line("W-show"))
before(Q, "    // A moment's rest, so that a window", line("W-left"))
