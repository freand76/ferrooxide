//! CXXRTL Debug Server Protocol server (`--cdsp [HOST:]PORT`): debug clients (waveform
//! viewers) attach to the running simulation, run and pause it and query the value history of
//! any signal. Spec: https://cxxrtl.org/protocol.html (protocol version 0).
//!
//! With `-i`, the interactive console runs next to the server (stdin): its run/step commands
//! (and breakpoints) move the simulation; the client then gets `simulation_paused`.
//!
//! Messages are JSON objects terminated by NUL. One client at a time (a new connection replaces
//! the old one); the simulation keeps its state across connections. Values are sent as
//! `base64(u32)`, which is two-state: x is sent as 1, z as 0. Reals are 64-bit items holding the
//! IEEE double. Arrays are not listed yet (every item is a plain node).

use crate::session::Session;
use ferrooxide_rt::{RunState, Sim};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{mpsc, Mutex, Once};
use std::time::{Duration, Instant};

/// An input of the server's event loop.
enum In {
    /// a client connected (client number)
    Connected(u32, TcpStream),
    /// a message from a client
    Msg(u32, String),
    /// a client's connection closed
    Closed(u32),
    /// a line typed on the console
    Console(String),
    /// the console input ended
    ConsoleEof,
}

/// What the simulation is doing.
#[derive(Clone, Copy, PartialEq)]
enum Status {
    /// waiting for a command
    Paused,
    /// running, to this time (None: to the end)
    Running(Option<u64>),
    /// `$finish` was called or nothing is left to simulate
    Finished,
}

/// A signal the client can see (an item).
struct Item {
    /// its signal
    sig: u32,
    /// its width
    width: u32,
    /// its declared lsb
    lsb: i64,
}

/// The CDSP server: one client at a time, the simulation and the value history.
struct Server {
    /// the simulation
    ses: Session,
    /// what the simulation is doing
    status: Status,
    /// femtoseconds per tick
    fs_per_tick: u128,
    /// scope id ("a b") -> nothing; the root scope is ""
    scopes: BTreeSet<String>,
    /// item id ("a b sig") -> item
    items: BTreeMap<String, Item>,
    /// reference name -> designated items
    refs: HashMap<String, Vec<String>>,
    /// the connected client: (number, connection)
    out: Option<(u32, TcpStream)>,
    /// the client was told the value history is full
    warned_full: bool,
    /// time steps per `advance_steps` call while running
    chunk: u64,
}

/// The commands the server handles.
const COMMANDS: &[&str] = &[
    "list_scopes",
    "list_items",
    "reference_items",
    "query_interval",
    "get_simulation_status",
    "run_simulation",
    "pause_simulation",
];

#[cfg(test)]
fn base64(bytes: &[u8]) -> String {
    let mut s = String::new();
    base64_into(bytes, &mut s);
    s
}

/// Append the base64 text of `bytes` to `s`.
fn base64_into(bytes: &[u8], s: &mut String) {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    s.reserve(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
}

/// The parent scope of a scope or item id (ids are space-separated paths).
fn parent(id: &str) -> &str {
    id.rfind(' ').map_or("", |i| &id[..i])
}

impl Server {
    /// A server for `sim` (not started yet): started, with the value history recording, at
    /// time 0.
    fn prepare(mut sim: Sim) -> Server {
        let mb: usize = std::env::var("FX_HISTORY_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(512);
        sim.history_start(mb << 20);
        sim.start();
        let st = sim.advance(Some(0));
        let precision = sim.precision();
        let mut ses = Session::from_sim(sim, precision, String::new());
        ses.mark_started();
        let mut srv = Server::new(ses);
        if st != RunState::Paused {
            srv.status = Status::Finished;
            srv.ses.finish();
            srv.ses.mark_finished();
        }
        srv.ses.sim.flush();
        srv
    }

    /// `restart`: the design loaded again replaces the simulation; the connections stay, the
    /// viewer is told that the time is 0 again.
    fn restart(&mut self, sim: Sim) {
        let traces = std::mem::take(&mut self.ses.traces);
        let mut fresh = Server::prepare(sim);
        fresh.out = self.out.take();
        // references to items that still exist
        for (name, ids) in std::mem::take(&mut self.refs) {
            let ids: Vec<String> = ids.into_iter().filter(|i| fresh.items.contains_key(i)).collect();
            fresh.refs.insert(name, ids);
        }
        // watches and breakpoints by name, as `restart` without --cdsp
        let notes = self.ses.carry_over(&mut fresh.ses);
        // (the old simulation is dropped here: its VCD files are complete before they are
        // written anew)
        *self = fresh;
        for n in notes {
            println!("{n}");
        }
        let report = self.ses.trace_again(traces);
        if !report.is_empty() {
            println!("{}", report.trim_start());
        }
        let t = self.time_str(0);
        self.send(json!({"type": "event", "event": "simulation_paused", "time": t, "cause": "until_time"}));
    }

    /// A server for session `ses` (paused at time 0).
    fn new(ses: Session) -> Server {
        let sim = &ses.sim;
        let fs_per_tick = 10u128.pow((15 + sim.precision()).clamp(0, 30) as u32);
        let mut scopes = BTreeSet::new();
        scopes.insert(String::new());
        let mut items = BTreeMap::new();
        for (name, sig) in sim.signal_names() {
            let info = sim.signal_info(*sig);
            if info.depth > 0 || name.contains(' ') {
                continue;
            }
            let id = name.replace('.', " ");
            let mut p = parent(&id);
            while !p.is_empty() {
                scopes.insert(p.to_string());
                p = parent(p);
            }
            items.insert(id, Item { sig: *sig, width: info.width, lsb: info.lsb.min(info.msb) });
        }
        Server { ses, status: Status::Paused, fs_per_tick, scopes, items, refs: HashMap::new(), out: None, warned_full: false, chunk: 64 }
    }

    /// A time in ticks as "s.fs" (seconds and femtoseconds).
    fn time_str(&self, ticks: u64) -> String {
        let fs = ticks as u128 * self.fs_per_tick;
        format!("{}.{:015}", fs / 1_000_000_000_000_000, fs % 1_000_000_000_000_000)
    }

    /// A time point ("s.fs") in ticks (rounded down).
    fn parse_time(&self, v: &Value) -> Option<u64> {
        let (s, f) = v.as_str()?.split_once('.')?;
        let s: u128 = s.parse().ok()?;
        let digits = f.len();
        let f: u128 = f.parse().ok()?;
        // the fraction is femtoseconds when it has 15 digits; scale shorter or longer ones
        let fs = if digits <= 15 { f * 10u128.pow(15 - digits as u32) } else { f / 10u128.pow(digits as u32 - 15) };
        Some(((s * 1_000_000_000_000_000 + fs) / self.fs_per_tick).min(u64::MAX as u128) as u64)
    }

    /// Send a message to the client.
    fn send(&mut self, v: Value) {
        self.send_text(serde_json::to_string(&v).unwrap());
    }

    /// Send a message text (NUL-terminated) to the client; a failed write drops the client.
    fn send_text(&mut self, mut text: String) {
        if let Some((_, s)) = &mut self.out {
            text.push('\0');
            if s.write_all(text.as_bytes()).is_err() {
                self.out = None;
            }
        }
    }

    /// Send an error message.
    fn error(&mut self, error: &str, message: String) {
        self.send(json!({"type": "error", "error": error, "message": message}));
    }

    /// The description of a scope (a module, without source information).
    fn scope_desc() -> Value {
        json!({"type": "module",
               "definition": {"src": null, "name": null, "attributes": {}},
               "instantiation": {"src": null, "attributes": {}}})
    }

    /// Handle a message from the client.
    fn handle(&mut self, text: &str) {
        let m: Value = match serde_json::from_str(text) {
            Ok(m) => m,
            Err(e) => return self.error("invalid_message", format!("not JSON: {e}")),
        };
        match m["type"].as_str() {
            Some("greeting") => {
                if m["version"] != json!(0) {
                    return self.error("invalid_version", format!("protocol version {} not supported", m["version"]));
                }
                self.send(json!({"type": "greeting", "version": 0, "commands": COMMANDS,
                    "events": ["simulation_paused", "simulation_finished"],
                    "features": {"item_values_encoding": ["base64(u32)"]}}));
            }
            Some("command") => self.command(&m),
            _ => self.error("invalid_message", "expected a greeting or a command".into()),
        }
    }

    /// Handle a command.
    fn command(&mut self, m: &Value) {
        let cmd = m["command"].as_str().unwrap_or("");
        match cmd {
            "list_scopes" => {
                let mut scopes = Map::new();
                for s in &self.scopes {
                    let keep = match m["scope"].as_str() {
                        None => true,
                        Some(p) => !s.is_empty() && parent(s) == p,
                    };
                    if keep {
                        scopes.insert(s.clone(), Self::scope_desc());
                    }
                }
                self.send(json!({"type": "response", "command": cmd, "scopes": scopes}));
            }
            "list_items" => {
                let mut items = Map::new();
                for (id, it) in &self.items {
                    if m["scope"].as_str().is_none_or(|p| parent(id) == p) {
                        items.insert(id.clone(), json!({"src": null, "type": "node", "width": it.width, "lsb_at": it.lsb,
                            "settable": false, "input": false, "output": false, "attributes": {}}));
                    }
                }
                self.send(json!({"type": "response", "command": cmd, "items": items}));
            }
            "reference_items" => {
                let Some(name) = m["reference"].as_str().filter(|r| !r.is_empty()) else {
                    return self.error("invalid_reference", "the reference name is empty".into());
                };
                if m["items"].is_null() {
                    self.refs.remove(name);
                    return self.send(json!({"type": "response", "command": cmd}));
                }
                let mut ids = Vec::new();
                for d in m["items"].as_array().into_iter().flatten() {
                    let id = d.get(0).and_then(Value::as_str).unwrap_or("");
                    if d.as_array().map_or(0, Vec::len) != 1 || !self.items.contains_key(id) {
                        return self.error("invalid_item", format!("unknown or unsupported item designation {d}"));
                    }
                    ids.push(id.to_string());
                }
                self.refs.insert(name.to_string(), ids);
                self.send(json!({"type": "response", "command": cmd}));
            }
            "query_interval" => self.query_interval(m),
            "get_simulation_status" => {
                let mut r = json!({"type": "response", "command": cmd, "latest_time": self.time_str(self.ses.sim.now())});
                r["status"] = json!(match self.status {
                    Status::Paused => "paused",
                    Status::Running(_) => "running",
                    Status::Finished => "finished",
                });
                if self.status == Status::Paused {
                    let next = self.ses.sim.next_event_time().unwrap_or(self.ses.sim.now());
                    r["next_sample_time"] = json!(self.time_str(next));
                }
                self.send(r);
            }
            "run_simulation" => {
                if self.status != Status::Paused {
                    return self.error("invalid_status", "the simulation is not paused".into());
                }
                let until = if m["until_time"].is_null() {
                    None
                } else {
                    match self.parse_time(&m["until_time"]) {
                        Some(t) => Some(t),
                        None => return self.error("invalid_args", format!("bad until_time {}", m["until_time"])),
                    }
                };
                self.status = Status::Running(until);
                self.send(json!({"type": "response", "command": cmd}));
            }
            "pause_simulation" => {
                if let Status::Running(_) = self.status {
                    self.status = Status::Paused;
                    self.ses.sim.flush();
                }
                let t = self.time_str(self.ses.sim.now());
                self.send(json!({"type": "response", "command": cmd, "time": t}));
            }
            _ => self.error("invalid_command", format!("unknown command '{cmd}'")),
        }
    }

    /// `query_interval`: the values of the referenced items over a time interval, from the history.
    fn query_interval(&mut self, m: &Value) {
        let (Some(b), Some(e)) = (self.parse_time(&m["interval"][0]), self.parse_time(&m["interval"][1])) else {
            return self.error("invalid_args", format!("bad interval {}", m["interval"]));
        };
        let now = self.ses.sim.now();
        if b > e || e > now {
            return self.error("invalid_args", format!("interval {} is outside [0, latest time]", m["interval"]));
        }
        let ids = match m["items"].as_str() {
            None => None,
            Some(r) => match self.refs.get(r) {
                Some(ids) => Some(ids),
                None => return self.error("invalid_reference", format!("unknown reference '{r}'")),
            },
        };
        let values = ids.is_some() && !m["item_values_encoding"].is_null();
        if values && m["item_values_encoding"] != json!("base64(u32)") {
            return self.error("invalid_args", format!("unsupported encoding {}", m["item_values_encoding"]));
        }
        let sigs: Vec<(u32, u32)> =
            ids.into_iter().flatten().map(|id| (self.items[id].sig, self.items[id].width)).collect();
        let only: Vec<u32> = sigs.iter().map(|&(s, _)| s).collect();
        self.ses.sim.history_mut().unwrap().prepare(&only);
        let h = self.ses.sim.history().unwrap();
        // sample times: the interval start, then every change of a referenced item
        let mut times = vec![b];
        for &(s, _) in &sigs {
            for i in h.count_upto(s, b)..h.count_upto(s, e) {
                times.push(h.time(s, i));
            }
        }
        times.sort_unstable();
        times.dedup();
        let mut cur: Vec<Option<usize>> = sigs.iter().map(|&(s, _)| h.index_at(s, b)).collect();
        // written as text: a long interval has hundreds of thousands of samples
        let diags = m["diagnostics"].as_bool() == Some(true);
        let mut out = String::with_capacity(64 + times.len() * (48 + if values { sigs.len() * 8 } else { 0 }));
        out.push_str(r#"{"command":"query_interval","samples":["#);
        let mut bytes = Vec::new();
        let mut plane = Vec::new();
        for (n, &t) in times.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            out.push('{');
            if diags {
                out.push_str(r#""diagnostics":[],"#);
            }
            if values {
                bytes.clear();
                for (k, &(s, w)) in sigs.iter().enumerate() {
                    let mut i = cur[k].map_or(0, |i| i + 1);
                    while i < h.count(s) && h.time(s, i) <= t {
                        i += 1;
                    }
                    cur[k] = i.checked_sub(1);
                    plane.clear();
                    plane.resize(w.div_ceil(64) as usize, 0);
                    if let Some(i) = cur[k] {
                        h.value_plane(s, i, &mut plane);
                    }
                    for j in 0..w.div_ceil(32) as usize {
                        bytes.extend_from_slice(&((plane[j / 2] >> (32 * (j % 2))) as u32).to_le_bytes());
                    }
                }
                out.push_str(r#""item_values":""#);
                base64_into(&bytes, &mut out);
                out.push_str(r#"","#);
            }
            out.push_str(r#""time":""#);
            out.push_str(&self.time_str(t));
            out.push_str(r#""}"#);
        }
        out.push_str(r#"],"type":"response"}"#);
        self.send_text(out);
    }

    /// Run a chunk of time steps of a running simulation (sized to take 10-40 ms, so a pause
    /// is handled quickly); emits the event when it stops.
    fn step(&mut self) {
        let Status::Running(until) = self.status else { return };
        let t0 = Instant::now();
        let st = self.ses.sim.advance_steps(until, self.chunk);
        let dt = t0.elapsed();
        if dt < Duration::from_millis(10) {
            self.chunk = (self.chunk * 2).min(1 << 20);
        } else if dt > Duration::from_millis(40) {
            self.chunk = (self.chunk / 2).max(1);
        }
        if st == RunState::Paused && until.is_some_and(|u| self.ses.sim.now() >= u) {
            self.status = Status::Paused;
            self.ses.sim.flush();
            let t = self.time_str(self.ses.sim.now());
            self.send(json!({"type": "event", "event": "simulation_paused", "time": t, "cause": "until_time"}));
            return;
        }
        if let Some(h) = self.ses.sim.history() {
            if let (Some(t), false) = (h.full_at, self.warned_full) {
                self.warned_full = true;
                eprintln!("ferrooxide: value history full at time {t} (FX_HISTORY_MB); later changes are not recorded");
            }
        }
        if st != RunState::Paused {
            self.status = Status::Finished;
            self.ses.finish();
            self.ses.mark_finished();
            let t = self.time_str(self.ses.sim.now());
            self.send(json!({"type": "event", "event": "simulation_finished", "time": t}));
        }
    }

    /// A console command (`-i`); false for quit. A command that moved the simulation is
    /// reported to the client.
    fn console(&mut self, line: &str) -> bool {
        let was_running = matches!(self.status, Status::Running(_));
        if was_running {
            self.status = Status::Paused; // the console takes over
        }
        let t0 = self.ses.time();
        match crate::repl::execute(&mut self.ses, line) {
            None => return false,
            Some(out) if out.is_empty() => {}
            Some(out) => println!("{out}"),
        }
        if self.ses.is_finished() && self.status != Status::Finished {
            self.status = Status::Finished;
            let t = self.time_str(self.ses.sim.now());
            self.send(json!({"type": "event", "event": "simulation_finished", "time": t}));
        } else if was_running || self.ses.time() != t0 {
            let t = self.time_str(self.ses.sim.now());
            self.send(json!({"type": "event", "event": "simulation_paused", "time": t, "cause": "until_time"}));
        }
        crate::repl::prompt();
        true
    }
}

/// Read NUL-terminated messages from a client's connection into the event loop.
fn reader(mut s: TcpStream, tx: mpsc::Sender<In>, msg: impl Fn(String) -> In, closed: In) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1 << 16];
    loop {
        let n = match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        while let Some(i) = buf.iter().position(|&c| c == 0) {
            let text = String::from_utf8_lossy(&buf[..i]).into_owned();
            buf.drain(..=i);
            if tx.send(msg(text)).is_err() {
                return;
            }
        }
    }
    let _ = tx.send(closed);
}

/// Console lines go to the current server (one stdin reader for all restarts).
static CONSOLE: Mutex<Option<mpsc::Sender<In>>> = Mutex::new(None);
/// (see `CONSOLE`)
static CONSOLE_READER: Once = Once::new();

/// Close the client's connection.
fn close_client(srv: &mut Server) {
    if let Some((_, s)) = srv.out.take() {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

/// Send console lines to the event loop `tx` (one reader thread for all servers).
fn console_input(tx: mpsc::Sender<In>) {
    *CONSOLE.lock().unwrap() = Some(tx);
    CONSOLE_READER.call_once(|| {
        std::thread::spawn(|| {
            let send = |m: In| {
                if let Some(t) = CONSOLE.lock().unwrap().as_ref() {
                    let _ = t.send(m);
                }
            };
            let mut con = crate::console::Console::new();
            loop {
                // (prompt again once the previous command's report is printed)
                crate::console::wait_ready();
                match con.read() {
                    Some(line) => send(In::Console(line)),
                    None => break,
                }
            }
            send(In::ConsoleEof);
        });
    });
}

/// Serve `sim` (not started yet) on `addr` until the process is stopped or (with `console`:
/// commands on stdin) the console quits. `restart` in the console loads the design again with
/// `reload`.
pub fn serve(
    sim: Sim,
    addr: &str,
    console: bool,
    reload: Option<&crate::session::LoadOptions>,
    traces: &[(String, Vec<String>)],
) -> Result<bool, String> {
    let addr = if addr.contains(':') { addr.to_string() } else { format!("127.0.0.1:{addr}") };
    let listener = TcpListener::bind(&addr).map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    // (port 0: the system picks one; report the real address)
    let addr = listener.local_addr().map_or(addr, |a| a.to_string());
    let mut srv = Server::prepare(sim);
    srv.ses.traces = traces.to_vec();
    let (tx, rx) = mpsc::channel();
    eprintln!("ferrooxide: debug server on {addr} (CXXRTL debug protocol, cxxrtl+tcp://{addr})");
    if console {
        console_input(tx.clone());
        crate::repl::prompt();
    }
    std::thread::spawn(move || {
        for (id, s) in listener.incoming().flatten().enumerate() {
            let id = id as u32;
            let _ = s.set_nodelay(true);
            let Ok(r) = s.try_clone() else { continue };
            if tx.send(In::Connected(id, s)).is_err() {
                return;
            }
            let tx = tx.clone();
            std::thread::spawn(move || reader(r, tx, move |m| In::Msg(id, m), In::Closed(id)));
        }
    });
    loop {
        let msg = if let Status::Running(_) = srv.status {
            match rx.try_recv() {
                Ok(m) => Some(m),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(srv.ses.sim.fatal),
            }
        } else {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return Ok(srv.ses.sim.fatal),
            }
        };
        match msg {
            Some(In::Connected(id, s)) => {
                if let Some((_, old)) = srv.out.take() {
                    let _ = old.shutdown(std::net::Shutdown::Both);
                }
                srv.out = Some((id, s));
            }
            Some(In::Msg(id, text)) if srv.out.as_ref().is_some_and(|o| o.0 == id) => srv.handle(&text),
            Some(In::Closed(id)) if srv.out.as_ref().is_some_and(|o| o.0 == id) => srv.out = None,
            Some(In::ConsoleEof) => {
                srv.ses.finish();
                return Ok(srv.ses.sim.fatal);
            }
            Some(In::Console(line)) if line.trim() == "restart" => {
                // the design as it is now, at time 0, on the same connections
                match reload.map(crate::session::load) {
                    None => println!("restart: the design's files are not known here"),
                    Some(Err(e)) => println!("restart failed: {e}"),
                    Some(Ok(ses)) => {
                        println!("restarted: {}", ses.load_report);
                        srv.restart(ses.sim);
                    }
                }
                crate::repl::prompt();
            }
            Some(In::Console(line)) => {
                if !srv.console(&line) {
                    srv.ses.finish();
                    close_client(&mut srv);
                    return Ok(srv.ses.sim.fatal);
                }
            }
            Some(_) => {}
            None => srv.step(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
