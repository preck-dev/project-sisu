"""One mutant for each rule of the message boxes; each must fail a test."""
import pathlib
import subprocess
import os

results = os.environ['JOB_RESULTS']
window = ['cargo', 'test', '--locked', '-p', 'preck-shell', '--lib', 'page_message']
places = ['cargo', 'test', '--locked', '-p', 'preck-shell', '--lib', 'select']
engine = ['xvfb-run', '-a', 'cargo', 'test', '--locked', '-p', 'servo', '--test', 'engine', '--', 'test_a_dialog_names_its_origin']
rules = 'preck/shell/src/page_message.rs'
app = 'preck/shell/src/app/page_message.rs'
focus = 'preck/shell/src/focus.rs'
mutants = [
    ('offer_first', rules, 'Some(*shown > 1)', 'Some(*shown > 0)', window),
    ('stop_ignored', rules, 'if self.stopped.contains(origin) {', 'if false {', window),
    ('forget', rules, '        self.stopped.clear();\n', '', window),
    ('turned', rules, "'\\u{202a}'..='\\u{202e}' | ", '', window),
    ('control', rules, "other if other.is_control() => ' ',", "other if other.is_control() => other,", window),
    ('length', rules, 'if cleaned.chars().count() > longest {', 'if false {', window),
    ('long_name', rules, 'if length > LONGEST_NAME {', 'if false {', window),
    ('escape', rules, 'Key::Escape => Some(Pressed::Answer(false)),', 'Key::Escape => None,', window),
    ('space_field', rules, 'Stop::Field => None,', 'Stop::Field => Some(Pressed::Answer(true)),', window),
    ('address_kept', app, 'Focus::Page | Focus::Message(_) | Focus::Select(_)', 'Focus::Page | Focus::Message(_) | Focus::Select(_) | Focus::Address', window),
    ('ours', app, '(self.tabs.active().content != Content::Web || self.ours().is_some())', '(false)', window),
    ('press_taken', app, 'self.select_took = Some(shortcut);', '', window),
    ('keyboard_back', app, 'None if matches!(self.focus, Focus::Message(_)) => self.set_focus(Focus::Page),', '', window),
    ('page_settles', focus, '''            Focus::Page => state
                .page_message
                .as_ref()
                .map_or(Focus::Page, |shown| Focus::Message(shown.first())),''', '            Focus::Page => Focus::Page,', window),
    ('disabled_places', 'preck/shell/src/select_view.rs', 'Row::Heading(_) => None,\n        }))', 'Row::Heading(_) => None,\n        }).take(1))', places),
    ('old_frames', 'components/script/dom/window/window.rs', 'document.top_level_origin().as_ref() != Some(document.origin().immutable())', 'false', engine),
]


def run(name, command):
    with open(f'{results}/{name}.log', 'w') as log:
        return subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, timeout=2400).returncode


def say(line):
    with open(f'{results}/mutants.txt', 'a') as summary:
        summary.write(line + '\n')
    print(line, flush=True)


say(f"clean window: {run('clean-window', window)}")
for test in ['test_alert_dialog', 'test_confirm_dialog', 'test_prompt_dialog', 'test_escape_is_consumed', 'test_has_follows_the_open_dialog', 'test_a_dialog_names', 'test_a_select_keeps']:
    say(f"clean engine {test}: {run('engine-' + test, engine[:-1] + [test])}")
for name, path, old, new, command in mutants:
    file = pathlib.Path(path)
    text = file.read_text()
    if text.count(old) != 1:
        say(f'{name}: NOT APPLIED ({text.count(old)})')
        continue
    file.write_text(text.replace(old, new))
    try:
        code = run(name, command)
    except subprocess.TimeoutExpired:
        code = 'timeout'
    finally:
        file.write_text(text)
    log = pathlib.Path(f'{results}/{name}.log').read_text(errors='replace')
    how = 'compile error' if 'could not compile' in log else 'test' if 'FAILED' in log or 'panicked' in log else 'other'
    say(f'{name} (must not be 0): {code} {how}')
