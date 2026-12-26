# Copyright (c) Preck.Dev
"""Takes each new rule out and expects a test to fail."""
import subprocess

S = "preck/shell/src/"
MUTANTS = [
    ("kinds-cross", S + "app/moved.rs", "    from == to\n", "    true\n"),
    ("row-never-left", S + "app/moved.rs", "    at.y > row_height() + OUT_OF_ROW ||\n",
     "    false && at.y > row_height() + OUT_OF_ROW ||\n"),
    ("own-window-not-on-top", S + "app/windows/moving.rs", "if within(&source).is_some() {", "if false {"),
    ("empty-window-stays", S + "app/windows/moving.rs", "let left = if moved.emptied {", "let left = if false {"),
    ("only-tab-offered-new", S + "tab_menu.rs", "if tabs.len() > 1 {", "if tabs.len() > 0 {"),
    ("once-left-behind", S + "permission/world.rs", "            self.once.insert((id, host, kind), source);\n",
     "            let _ = (host, kind, source);\n"),
    ("moved-kept-as-closed", S + "app/moved.rs", "let tab = from.tabs.take(index)?;",
     "let tab = from.tabs.close(index)?;"),
    ("moved-not-shown", S + "app/moved.rs", "let mut shown = to.show_tab(place);",
     "let mut shown = Task::<Message>::none();"),
    ("new-window-always-ordinary", S + "app/startup.rs", """            self.kind,
        )
    }

    /// One more window of this window's size""", """            WindowKind::Ordinary,
        )
    }

    /// One more window of this window's size"""),
    ("jitter-is-a-drag", S + "app/moved.rs", "if out_of_row(at, self.window_width) {", "if true {"),
    ("straight-pull-is-no-drag", S + "app/moved.rs", "self.hand.pulled_out();", ""),
    ("drop-in-window-x", S + "app/moved.rs", "hit(x - self.row_left(),", "hit(x,"),
    ("drop-without-mark-room", S + "app/moved.rs", "look::GAP + self.mark_room()\n", "look::GAP\n"),
]
for name, path, old, new in MUTANTS:
    assert open(path).read().count(old) == 1, name
for name, path, old, new in MUTANTS:
    text = open(path).read()
    assert text.count(old) == 1, name
    open(path, "w").write(text.replace(old, new))
    done = subprocess.run("cargo test --locked -q -p preck-shell --lib".split(), capture_output=True, text=True)
    failed = [l for l in done.stdout.splitlines() if l.startswith("    ") and "::" in l]
    built = "test result:" in done.stdout
    print(f"MUTANT {name}: {'did not build' if not built else 'caught' if done.returncode else 'SURVIVED'} {failed[:3]}", flush=True)
    if not built:
        print(done.stderr[-1500:])
    open(path, "w").write(text)

# The engine's refusal of a move to a lost device.
path = "components/paint/paint.rs"
text = open(path).read()
old = "if rendering_context.is_device_lost() ||"
assert text.count(old) == 1
open(path, "w").write(text.replace(old, "if false ||"))
done = subprocess.run("cargo test --locked -q -p servo --test move_webview -- --exact "
                      "test_a_page_moves_to_another_rendering_context_without_loading_again".split(),
                      capture_output=True, text=True)
print(f"MUTANT move-into-lost-device: {'caught' if done.returncode else 'SURVIVED'}")
print(done.stdout[-600:])
open(path, "w").write(text)
