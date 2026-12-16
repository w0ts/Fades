//! Mapping scripts: a short program in the Rhai language that plays one
//! mapping's input in place of the plain mapping. A script runs on the
//! interface thread, where mappings are handled, and gives back what a
//! mapping gives: actions with their triggers. The audio thread never runs
//! one and never waits for one.
//!
//! A script reads the event that started it, the modifier layer of its
//! port, what the controllers are shown, its own state (kept in memory
//! while the app runs) and the time. It can send actions, set modifiers,
//! send MIDI to its controller at a limited rate, set timers and write log
//! lines at a limited rate. It reaches nothing else: no files, network,
//! settings or library. Each run has an operations budget and memory,
//! stack and depth caps; a script that breaks one, or fails, is turned off
//! for the session.

mod api;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rhai::{AST, Dynamic, Engine, EvalAltResult, ParseError, Scope};

use crate::feedback::Feedback;
use crate::modifier::Modifiers;
use crate::{Action, Input, InputEvent, Mapping, Trigger};

/// The caps every run of a script keeps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Operations per event (a loop step, a call, an expression).
    pub operations: u64,
    /// Function calls inside one another.
    pub call_levels: usize,
    /// Expressions inside one another, at the top and inside functions.
    pub expr_depth: usize,
    pub function_expr_depth: usize,
    /// The longest string, array and map.
    pub string_size: usize,
    pub array_size: usize,
    pub map_size: usize,
    /// Variables alive at once.
    pub variables: usize,
    /// The script's own state, roughly in bytes.
    pub state_bytes: usize,
    /// Actions one event may send.
    pub actions: usize,
    /// Timers waiting at once.
    pub timers: usize,
    /// The longest a timer may wait, in milliseconds.
    pub timer_ms: u64,
    /// MIDI messages and log lines a second; more are dropped.
    pub midi_per_second: u32,
    pub logs_per_second: u32,
    /// The longest MIDI message (a short system-exclusive one fits).
    pub midi_bytes: usize,
    /// The longest log line kept, in characters.
    pub log_chars: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            operations: 10_000,
            call_levels: 16,
            expr_depth: 48,
            function_expr_depth: 32,
            string_size: 1024,
            array_size: 256,
            map_size: 256,
            variables: 64,
            state_bytes: 16 * 1024,
            actions: 32,
            timers: 8,
            timer_ms: 60_000,
            midi_per_second: 200,
            logs_per_second: 10,
            midi_bytes: 64,
            log_chars: 200,
        }
    }
}

/// What went wrong with a script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// It does not compile.
    Syntax,
    /// It failed while running.
    Runtime,
    /// It went past a limit: operations, memory, stack or depth.
    Limit,
}

/// A script's error: where it is and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptError {
    pub kind: ErrorKind,
    /// The line (from 1) the error is on, when known.
    pub line: Option<usize>,
    pub message: String,
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl ScriptError {
    fn limit(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Limit,
            line: None,
            message: message.into(),
        }
    }

    fn from_parse(e: &ParseError) -> Self {
        let kind = match e.err_type() {
            rhai::ParseErrorType::ExprTooDeep | rhai::ParseErrorType::LiteralTooLarge(..) => {
                ErrorKind::Limit
            }
            _ => ErrorKind::Syntax,
        };
        Self {
            kind,
            line: e.position().line(),
            message: e.err_type().to_string(),
        }
    }

    fn from_eval(e: &EvalAltResult) -> Self {
        let inner = e.unwrap_inner();
        let kind = match inner {
            EvalAltResult::ErrorTooManyOperations(_)
            | EvalAltResult::ErrorTooManyVariables(_)
            | EvalAltResult::ErrorTooManyModules(_)
            | EvalAltResult::ErrorStackOverflow(_)
            | EvalAltResult::ErrorDataTooLarge(..) => ErrorKind::Limit,
            EvalAltResult::ErrorParsing(..) => ErrorKind::Syntax,
            _ => ErrorKind::Runtime,
        };
        let mut message = inner.to_string();
        if let Some(at) = message.rfind(" (line ") {
            message.truncate(at);
        }
        let line = inner.position().line().or_else(|| e.position().line());
        Self {
            kind,
            line,
            message,
        }
    }
}

/// Why a script runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Cause {
    /// Its mapping's input moved.
    Input(InputEvent),
    /// A timer it set, by the name it gave.
    Timer(String),
}

/// What a script reads besides the event.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// The MIDI port of the controller (`None`: the keyboard or a native
    /// controller).
    pub port: Option<&'a str>,
    /// The modifier layer of that port.
    pub modifiers: Modifiers,
    /// What the controllers are shown.
    pub shown: &'a Feedback,
    /// Milliseconds since the scripts started (the app's start).
    pub now_ms: u64,
}

/// What one run of a script did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Output {
    /// The actions sent, as a mapping sends them.
    pub triggers: Vec<(Action, Trigger)>,
    /// Modifiers of the port set: (modifier from 0, value up to
    /// [`crate::modifier::MAX`]).
    pub modifiers: Vec<(usize, u8)>,
    /// MIDI messages for the controller's output port.
    pub midi: Vec<Vec<u8>>,
    /// Timers set: (milliseconds to wait, name).
    pub timers: Vec<(u64, String)>,
    /// Timers cancelled, by name.
    pub cancels: Vec<String>,
    /// Log lines.
    pub logs: Vec<String>,
}

/// What came of running a script.
#[derive(Debug, Clone, PartialEq)]
pub enum Run {
    Done(Output),
    /// It failed or broke a limit just now: turned off for the session.
    Failed(ScriptError),
    /// Turned off earlier: it did not run.
    Off,
}

/// Which script is which: its text, on its mapping's controller and input. A
/// script edited is a new one (its state starts again, and a script that
/// was turned off gets another go).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScriptKey {
    pub source: String,
    pub input: Input,
    pub port: Option<String>,
    pub native: Option<String>,
}

impl ScriptKey {
    pub fn of(m: &Mapping) -> Self {
        Self {
            source: m.script.clone(),
            input: m.input.clone(),
            port: m.port.clone(),
            native: m.native.clone(),
        }
    }
}

/// So many things in so long: a second at a time.
#[derive(Debug, Clone, Copy, Default)]
struct Window {
    start_ms: u64,
    count: u32,
}

impl Window {
    fn allow(&mut self, now_ms: u64, per_second: u32) -> bool {
        if now_ms.saturating_sub(self.start_ms) >= 1000 {
            self.start_ms = now_ms;
            self.count = 0;
        }
        let allowed = self.count < per_second;
        if allowed {
            self.count += 1;
        }
        allowed
    }
}

struct Script {
    ast: Option<AST>,
    state: Dynamic,
    off: Option<ScriptError>,
    midi: Window,
    logs: Window,
}

#[derive(Debug, Clone, PartialEq)]
struct Timer {
    key: ScriptKey,
    name: String,
    due_ms: u64,
}

/// What the functions a script calls share with the host during a run.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    /// The action of the mapping running (on its target deck).
    pub own: Option<Action>,
    pub shown: Feedback,
    pub modifiers: Modifiers,
    pub out: Output,
    pub limits: Limits,
}

/// Compiles and runs the mapping scripts, keeps their state and timers.
pub struct Host {
    engine: Engine,
    shared: Rc<RefCell<Shared>>,
    scripts: HashMap<ScriptKey, Script>,
    timers: Vec<Timer>,
    limits: Limits,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("scripts", &self.scripts.len())
            .field("timers", &self.timers)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Default for Host {
    fn default() -> Self {
        Self::new(Limits::default())
    }
}

/// The names a script reads, known when it compiles (a name mistyped is
/// an error as it is typed).
const VARIABLES: [&str; 4] = ["event", "state", "shown", "elapsed"];

impl Host {
    pub fn new(limits: Limits) -> Self {
        let shared = Rc::new(RefCell::new(Shared {
            limits,
            ..Shared::default()
        }));
        Self {
            engine: api::engine(&shared, &limits),
            shared,
            scripts: HashMap::new(),
            timers: Vec::new(),
            limits,
        }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    fn compile(&self, source: &str) -> Result<AST, ScriptError> {
        let mut scope = Scope::new();
        for name in VARIABLES {
            scope.push(name, ());
        }
        self.engine
            .compile_with_scope(&scope, source)
            .map_err(|e| ScriptError::from_parse(&e))
    }

    /// Whether `source` compiles; empty is no script, and fine.
    pub fn check(&self, source: &str) -> Result<(), ScriptError> {
        if source.trim().is_empty() {
            return Ok(());
        }
        self.compile(source).map(drop)
    }

    /// The error that turned the script of `m` off this session, if one
    /// did.
    pub fn error(&self, m: &Mapping) -> Option<&ScriptError> {
        self.scripts
            .get(&ScriptKey::of(m))
            .and_then(|s| s.off.as_ref())
    }

    /// Forgets the scripts and timers no mapping of `mappings` has any
    /// more (edited or removed).
    pub fn retain(&mut self, mappings: &[Mapping]) {
        let keys: Vec<ScriptKey> = mappings
            .iter()
            .filter(|m| !m.script.is_empty())
            .map(ScriptKey::of)
            .collect();
        self.scripts.retain(|k, _| keys.contains(k));
        self.timers.retain(|t| keys.contains(&t.key));
    }

    /// The timers due at `now_ms`, in the order they fell due: the
    /// script to call again and the timer's name. They are gone once
    /// returned.
    pub fn due(&mut self, now_ms: u64) -> Vec<(ScriptKey, String)> {
        let mut due: Vec<Timer> = Vec::new();
        self.timers.retain(|t| {
            let ready = t.due_ms <= now_ms;
            if ready {
                due.push(t.clone());
            }
            !ready
        });
        due.sort_by_key(|t| t.due_ms);
        due.into_iter().map(|t| (t.key, t.name)).collect()
    }

    /// When the next timer falls due.
    pub fn next_due(&self) -> Option<u64> {
        self.timers.iter().map(|t| t.due_ms).min()
    }

    /// Runs the script of mapping `m`, whose action is `action` now (its
    /// target deck worked out), for `cause`. Its first run compiles it.
    pub fn run(&mut self, m: &Mapping, action: Action, cause: &Cause, ctx: &Context) -> Run {
        if m.script.trim().is_empty() {
            return Run::Done(Output::default());
        }
        let key = ScriptKey::of(m);
        if !self.scripts.contains_key(&key) {
            let script = match self.compile(&m.script) {
                Ok(ast) => Script {
                    ast: Some(ast),
                    state: Dynamic::from_map(rhai::Map::new()),
                    off: None,
                    midi: Window::default(),
                    logs: Window::default(),
                },
                Err(e) => {
                    self.scripts.insert(key, off_script(e.clone()));
                    return Run::Failed(e);
                }
            };
            self.scripts.insert(key.clone(), script);
        }
        let Some(script) = self.scripts.get_mut(&key) else {
            return Run::Off;
        };
        let Some(ast) = script.ast.as_ref().filter(|_| script.off.is_none()) else {
            return Run::Off;
        };
        {
            let mut shared = self.shared.borrow_mut();
            shared.own = Some(action);
            shared.shown = *ctx.shown;
            shared.modifiers = ctx.modifiers;
            shared.out = Output::default();
        }
        let mut scope = Scope::new();
        scope.push("event", api::event_map(cause, ctx.port));
        scope.push("state", std::mem::take(&mut script.state));
        scope.push("shown", api::shown_map(ctx.shown));
        scope.push(
            "elapsed",
            rhai::INT::try_from(ctx.now_ms).unwrap_or(rhai::INT::MAX),
        );
        let result = self.engine.run_ast_with_scope(&mut scope, ast);
        let out = std::mem::take(&mut self.shared.borrow_mut().out);
        script.state = scope
            .get_value::<Dynamic>("state")
            .unwrap_or_else(|| Dynamic::from_map(rhai::Map::new()));
        let failure = match result {
            Err(e) => Some(ScriptError::from_eval(&e)),
            Ok(()) if api::size_of(&script.state) > self.limits.state_bytes => Some(
                ScriptError::limit(format!("state over {} bytes", self.limits.state_bytes)),
            ),
            Ok(()) => None,
        };
        if let Some(e) = failure {
            return self.turn_off(&key, e);
        }
        let out = self.keep(&key, out, ctx.now_ms);
        match out {
            Ok(out) => Run::Done(out),
            Err(e) => self.turn_off(&key, e),
        }
    }

    fn turn_off(&mut self, key: &ScriptKey, e: ScriptError) -> Run {
        if let Some(s) = self.scripts.get_mut(key) {
            s.off = Some(e.clone());
            s.state = Dynamic::UNIT;
        }
        self.timers.retain(|t| &t.key != key);
        Run::Failed(e)
    }

    /// Applies the rate limits to the MIDI and log lines of a run and
    /// keeps its timers.
    fn keep(
        &mut self,
        key: &ScriptKey,
        mut out: Output,
        now_ms: u64,
    ) -> Result<Output, ScriptError> {
        let limits = self.limits;
        if let Some(s) = self.scripts.get_mut(key) {
            out.midi
                .retain(|_| s.midi.allow(now_ms, limits.midi_per_second));
            out.logs
                .retain(|_| s.logs.allow(now_ms, limits.logs_per_second));
        }
        self.timers
            .retain(|t| !(&t.key == key && out.cancels.contains(&t.name)));
        for (delay, name) in &out.timers {
            self.timers.retain(|t| !(&t.key == key && &t.name == name));
            if self.timers.iter().filter(|t| &t.key == key).count() >= limits.timers {
                return Err(ScriptError::limit(format!(
                    "more than {} timers at once",
                    limits.timers
                )));
            }
            self.timers.push(Timer {
                key: key.clone(),
                name: name.clone(),
                due_ms: now_ms.saturating_add(*delay),
            });
        }
        Ok(out)
    }
}

fn off_script(e: ScriptError) -> Script {
    Script {
        ast: None,
        state: Dynamic::UNIT,
        off: Some(e),
        midi: Window::default(),
        logs: Window::default(),
    }
}

/// The example scripts, by name: the scripting guide
/// (`docs/midi-learn/scripting.md`) shows the same text, and the tests run
/// each one.
pub const EXAMPLES: [(&str, &str); 3] = [
    ("Invert a knob", INVERT),
    ("A button that toggles two actions", TOGGLE_TWO),
    ("A shift-style layer with a timer", SHIFT_LAYER),
];

const INVERT: &str = "\
// The knob turned up sets its control down, and the other way round.
set(1.0 - event.value);
";

const TOGGLE_TWO: &str = "\
// Each press sends the next of two actions: deck A's play, then deck B's.
if event.pressed == true {
    state.second = state.second != true;
    if state.second {
        press(#{ action: \"PlayPause\", deck: 0 });
    } else {
        press(#{ action: \"PlayPause\", deck: 1 });
    }
}
";

const SHIFT_LAYER: &str = "\
// Holds modifier M1 while the button is down. A short tap keeps M1 on
// for two seconds instead, so the next control can be reached with the
// same hand; the timer lets it go.
if event.kind == \"timer\" {
    set_modifier(1, 0);
} else if event.pressed == true {
    state.down_at = elapsed;
    cancel(\"release\");
    set_modifier(1, 7);
} else if event.pressed == false {
    if elapsed - (state.down_at ?? 0) < 250 {
        after(2000, \"release\");
    } else {
        set_modifier(1, 0);
    }
}
";
