//! ADR-097: the engine runs in child processes, so that a crash in one
//! translation unit costs that unit only.
//!
//! The child is this same executable, started with the hidden command
//! [`COMMAND`]. It says its engine version first, then answers one request at a
//! time over its standard streams until its input closes. A message is its
//! length (8 bytes, little endian) and its bytes; an answer starts with the
//! engine's status code (4 bytes), then the result, or the status message for
//! a code other than 0.

use std::ffi::c_int;
use std::io::{self, BufReader, Read, Write};
use std::panic::AssertUnwindSafe;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Mutex, PoisonError, mpsc};

use lcm_cpp_bridge::{BridgeError, Engine, engine_version};

/// The hidden command that runs [`serve`].
pub(crate) const COMMAND: &str = "engine-process";

/// Clang's front end recurses deeply and counts on the 8 MiB of a main thread;
/// Rust's default thread stack is smaller. The same size for every number of
/// jobs, so that the number never decides whether a deeply nested input is
/// analyzed.
const ENGINE_STACK_BYTES: usize = 16 << 20;

/// Why an engine call gave no result.
#[derive(Debug)]
pub(crate) enum CallError {
    /// The engine cannot be used at all, whatever the input is.
    Unusable(String),
    /// The engine says that it cannot read the source file.
    Unreadable(String),
    /// The call ended without a result: the process crashed, or the engine
    /// reported an error of its own.
    NoResult(String),
}

/// What runs the engine: the child processes; in unit tests also the engine in
/// this process.
pub(crate) trait EngineCalls: Sync {
    /// The engine's result of one request, as it came.
    fn call(&self, request: &str) -> Result<String, CallError>;
}

/// The child processes of one analysis. One is started when a call finds none
/// idle, so there are never more than jobs that call at once, and none when
/// the cache answers everything.
#[derive(Default)]
pub(crate) struct EngineProcesses {
    idle: Mutex<Vec<EngineProcess>>,
}

impl EngineCalls for EngineProcesses {
    fn call(&self, request: &str) -> Result<String, CallError> {
        let idle = || self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        let found = idle().pop();
        let mut process = match found {
            Some(process) => process,
            None => {
                // One start at a time: a child that inherited another one's
                // pipe would keep it from ending with this process.
                let spawned = {
                    let _starting = idle();
                    EngineProcess::spawn()
                };
                spawned
                    .and_then(EngineProcess::greeted)
                    .map_err(CallError::Unusable)?
            }
        };
        match process.ask(request) {
            Ok((code, body)) => {
                idle().push(process);
                answer(code, body)
            }
            Err(_) => Err(CallError::NoResult(process.ended())),
        }
    }
}

fn answer(code: i32, body: Vec<u8>) -> Result<String, CallError> {
    let text = String::from_utf8_lossy(&body).into_owned();
    match code {
        0 => Ok(text),
        lcm_cpp_bridge::UNREADABLE_FILE => Err(CallError::Unreadable(text)),
        code => Err(CallError::NoResult(format!(
            "the engine failed with code {code}: {text}"
        ))),
    }
}

struct EngineProcess {
    child: Child,
    answers: BufReader<ChildStdout>,
}

impl EngineProcess {
    fn spawn() -> Result<Self, String> {
        let failed = |err: io::Error| format!("cannot start the engine process: {err}");
        let mut child = Command::new(std::env::current_exe().map_err(failed)?)
            .arg(COMMAND)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let answers = BufReader::new(child.stdout.take().expect("piped"));
        Ok(Self { child, answers })
    }

    /// The process once it has said its version, which must be this one's: the
    /// executable may have been replaced since this process started.
    fn greeted(mut self) -> Result<Self, String> {
        let version = engine_version();
        match read_message(&mut self.answers) {
            Ok(Some(said)) if said == version.as_bytes() => Ok(self),
            Ok(Some(said)) => Err(format!(
                "the engine process is `{}`, not `{version}`",
                String::from_utf8_lossy(&said)
            )),
            Ok(None) | Err(_) => Err(format!("{} before it was ready", self.ended())),
        }
    }

    fn ask(&mut self, request: &str) -> io::Result<(i32, Vec<u8>)> {
        write_message(
            self.child.stdin.as_mut().expect("piped"),
            request.as_bytes(),
        )?;
        let mut answer = read_message(&mut self.answers)?.ok_or(io::ErrorKind::UnexpectedEof)?;
        let (code, _) = answer
            .split_first_chunk::<4>()
            .ok_or(io::ErrorKind::InvalidData)?;
        let code = i32::from_le_bytes(*code);
        answer.drain(..size_of::<i32>());
        Ok((code, answer))
    }

    /// How the process ended, once it has.
    fn ended(&mut self) -> String {
        match self.child.wait() {
            Ok(status) => format!("the engine process ended ({status})"),
            Err(err) => format!("the engine process was lost ({err})"),
        }
    }
}

impl Drop for EngineProcess {
    fn drop(&mut self) {
        // Closes its input first, which ends it.
        let _ = self.child.wait();
    }
}

fn write_message(to: &mut impl Write, message: &[u8]) -> io::Result<()> {
    to.write_all(&(message.len() as u64).to_le_bytes())?;
    to.write_all(message)?;
    to.flush()
}

/// The next message; `None` at the end of the stream.
fn read_message(from: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 8];
    match from.read_exact(&mut length) {
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    }
    let length = u64::from_le_bytes(length);
    let mut message = Vec::new();
    from.take(length).read_to_end(&mut message)?;
    if message.len() as u64 != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Some(message))
}

/// The child: answers requests until its input closes. That ends it at once,
/// also while the engine runs: nobody waits for the answer any more.
pub(crate) fn serve() -> ! {
    no_crash_dialog();
    let (requests, received) = mpsc::channel::<Vec<u8>>();
    let engine = std::thread::Builder::new()
        .stack_size(ENGINE_STACK_BYTES)
        .spawn(move || {
            // Whatever ends this thread ends the process: the parent waits.
            let _ = std::panic::catch_unwind(AssertUnwindSafe(|| answer_all(&received)));
            end(1)
        });
    if engine.is_err() {
        end(1);
    }
    let mut input = io::stdin().lock();
    while let Ok(Some(request)) = read_message(&mut input) {
        if requests.send(request).is_err() {
            break;
        }
    }
    end(0)
}

fn answer_all(requests: &mpsc::Receiver<Vec<u8>>) -> Option<()> {
    let engine = Engine::load().ok()?;
    let mut output = io::stdout().lock();
    write_message(&mut output, engine_version().as_bytes()).ok()?;
    for request in requests {
        let (code, body) = match engine.call(&String::from_utf8(request).ok()?) {
            Ok(result) => (0, result),
            Err(BridgeError::Engine { code, message }) => (code, message),
            Err(err) => (-1, err.to_string()),
        };
        let mut answer = Vec::with_capacity(size_of::<i32>() + body.len());
        answer.extend(code.to_le_bytes());
        answer.extend(body.into_bytes());
        write_message(&mut output, &answer).ok()?;
    }
    Some(())
}

/// End this process without the C++ runtime's cleanup, which must not run
/// while another thread is in the engine.
fn end(code: c_int) -> ! {
    unsafe extern "C" {
        fn _exit(code: c_int) -> !;
    }
    // SAFETY: `_exit` only ends the process; every message was flushed.
    unsafe { _exit(code) }
}

/// Windows shows a dialog for a crash, and waits for the user, unless the
/// process asks it not to.
#[cfg(windows)]
fn no_crash_dialog() {
    const SEM_FAILCRITICALERRORS: u32 = 0x0001;
    const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;
    const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetErrorMode(mode: u32) -> u32;
    }
    // SAFETY: `SetErrorMode` takes any combination of its flags.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX)
    };
}

#[cfg(not(windows))]
fn no_crash_dialog() {}

/// Unit tests of what is done with the results run the engine directly.
#[cfg(test)]
impl EngineCalls for Engine {
    fn call(&self, request: &str) -> Result<String, CallError> {
        Engine::call(self, request).map_err(|err| CallError::NoResult(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 契約: ADR-097。版を名乗る前に終わる子では、入力によらず解析を始められない。ここの実行
    /// ファイルは試験のもので、`COMMAND`を知らない。
    #[test]
    fn a_process_that_is_not_the_engine_is_unusable() {
        match EngineProcesses::default().call("{}") {
            Err(CallError::Unusable(message)) => {
                assert!(message.ends_with("before it was ready"), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }
}
